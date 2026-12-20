//! One data model for the terminal, a portable report and the live monitor.
//! Never serialize a whole plan, request, environment, policy or working path.
use super::*;
use crate::handoff::{binary, digest};
use std::collections::{BTreeMap, BTreeSet};
use sth_factory::{diffscan, providers::Access};

#[derive(Args, Debug)]
pub struct Options {
    #[command(flatten)]
    pub run: RunDir,
    /// Embed stdout/stderr excerpts and failure details. Inspect these before sharing.
    #[arg(long)]
    pub include_logs: bool,
    /// Omit patch text, free-form reports and log excerpts.
    #[arg(long, conflicts_with = "include_logs")]
    pub metadata_only: bool,
}

impl Options {
    pub fn demo(run_dir: PathBuf) -> Self {
        Self {
            run: RunDir { run_dir },
            include_logs: true,
            metadata_only: false,
        }
    }
}

fn field(text: &str, root: &Path) -> String {
    if diffscan::contains_secret(text) {
        return "[redacted]".to_owned();
    }
    let mut text = clean(text);
    for (path, label) in [
        (root.canonicalize().ok(), "[run]"),
        (Some(root.to_path_buf()), "[run]"),
        (
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from),
            "[home]",
        ),
    ] {
        if let Some(dir) = path
            && dir.is_absolute()
            && dir.parent().is_some()
            && let Some(s) = dir.to_str()
        {
            text = text.replace(s, label);
        }
    }
    if text.len() > 12000 {
        let start = text.ceil_char_boundary(text.len() - 12000);
        text = format!("…\n{}", &text[start..]);
    }
    text
}

struct Collector<'a> {
    root: &'a Path,
    logs: bool,
    metadata: bool,
    remaining: usize,
    patches: BTreeMap<String, Value>,
}

impl Collector<'_> {
    fn excerpt(&mut self, dir: &Path, name: &str, hash: Option<&String>) -> Result<Option<String>> {
        if self.metadata || self.remaining < 12000 {
            return Ok(None);
        }
        let Some(expected) = hash else {
            return Ok(None);
        };
        let bytes = factory::read_evidence(self.root, &dir.join(name), 16 * 1024 * 1024)?;
        ensure!(digest(&bytes) == *expected, "{name} changed during review");
        if bytes.is_empty() {
            return Ok(None);
        }
        let text = field(&String::from_utf8_lossy(&bytes), self.root);
        self.remaining = self.remaining.saturating_sub(text.len());
        Ok(Some(text))
    }

    fn patch(&mut self, dir: &Path, name: &str, hash: &Option<String>) -> Result<()> {
        let Some(hash) = hash else { return Ok(()) };
        if self.patches.contains_key(hash) {
            return Ok(());
        }
        let bytes = factory::read_evidence(self.root, &dir.join(name), 16 * 1024 * 1024)?;
        ensure!(digest(&bytes) == *hash, "{name} changed during review");
        let text = String::from_utf8_lossy(&bytes);
        let mut totals = [0_usize; 3];
        let mut in_hunk = false;
        for line in text.lines() {
            if line.starts_with("diff --git ") {
                totals[0] += 1;
                in_hunk = false;
            } else if line.starts_with("@@ ") {
                in_hunk = true;
            } else if in_hunk && line.starts_with('+') {
                totals[1] += 1;
            } else if in_hunk && line.starts_with('-') {
                totals[2] += 1;
            }
        }
        let hidden = if diffscan::contains_secret(&text) {
            Some("credentials")
        } else if self.metadata {
            Some("metadata")
        } else if std::str::from_utf8(&bytes).is_err() || binary(&text) {
            Some("binary")
        } else if bytes.len() > self.remaining.min(512 * 1024)
            || text.lines().take(6001).count() > 6000
        {
            Some("size")
        } else {
            self.remaining -= bytes.len();
            None
        };
        let content = hidden.is_none().then_some(text.as_ref());
        let risks = diffscan::sensitive_changes(&text);
        let test_warnings = diffscan::weakened_tests(&text);
        let warnings = if hidden.is_none() {
            test_warnings
                .iter()
                .take(20)
                .map(|s| field(s, self.root))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        self.patches.insert(hash.clone(),json!({"bytes":bytes.len(),"files":totals[0],"added":totals[1],"removed":totals[2],"text":content,"hidden":hidden,"attention":risks,"test_warnings":test_warnings.len(),"warnings":warnings}));
        Ok(())
    }

    fn attempt(
        &mut self,
        dir: &Path,
        result: &factory::TaskResult,
        review: bool,
        number: usize,
    ) -> Result<Value> {
        self.patch(dir, "changes.patch", &result.patch_sha256)?;
        self.patch(dir, "delta.patch", &result.delta_sha256)?;
        let report = self.excerpt(dir, "report.md", result.report_sha256.as_ref())?;
        let verdict = if review {
            // Derive the verdict even in metadata-only mode. No prose is exposed.
            if let Some(hash) = &result.report_sha256 {
                let bytes =
                    factory::read_evidence(self.root, &dir.join("report.md"), 16 * 1024 * 1024)?;
                ensure!(digest(&bytes) == *hash, "report changed during review");
                factory::verdict(std::str::from_utf8(&bytes)?)
                    .map(|v| json!({"pass":v.pass,"escalate":v.escalate}))
            } else {
                None
            }
        } else {
            None
        };
        let mut data = json!({"number":number,"status":result.status,"duration":result.duration_seconds,
            "patch":result.patch_sha256,"delta":result.delta_sha256,"report":report,"verdict":verdict,
            "sandbox":result.security_sandbox,"evidence_count":result.evidence_sha256.len()});
        if self.logs && !self.metadata {
            data["error"] = json!(
                result
                    .error
                    .as_ref()
                    .map(|message| field(message, self.root))
            );
            for (key, file) in [("stdout", "runtime.stdout"), ("stderr", "runtime.stderr")] {
                // Agent subprocess output can include private reasoning and raw prompts.
                // Its verified final report is already available separately.
                if key == "stdout" && result.report_sha256.is_some() {
                    continue;
                }
                let hash = result.evidence_sha256.get(file);
                data[key] = json!(self.excerpt(dir, file, hash)?);
            }
        }
        Ok(data)
    }

    fn history(
        &mut self,
        task: &factory::Task,
        latest: &factory::TaskResult,
    ) -> Result<Vec<Value>> {
        let review = task.is_worker() && task.access == Some(Access::Read);
        let dir = Path::new("tasks").join(&task.id);
        let mut records = vec![self.attempt(&dir, latest, review, latest.attempts)?];
        let mut result = latest.clone();
        while let Some(expected) = result.previous_sha256 {
            let n = result
                .attempts
                .saturating_sub(usize::from(result.status != "blocked"));
            ensure!(records.len() <= 5 && n > 0, "invalid history");
            let previous = dir.join(format!("attempt-{n}"));
            let bytes =
                factory::read_evidence(self.root, &previous.join("result.json"), 32 * 1024 * 1024)?;
            ensure!(
                digest(&bytes) == expected,
                "attempt changed during inspection"
            );
            result = serde_json::from_slice(&bytes)?;
            records.push(self.attempt(&previous, &result, review, n)?);
        }
        records.reverse();
        Ok(records)
    }
}

pub fn snapshot(options: &Options) -> Result<Value> {
    let root = &options.run.run_dir;
    let info = factory::inspect_run(root)?;
    let complete =
        !info.supervisor_active && info.base.is_some() && root.join("summary.json").try_exists()?;
    let verified = if complete {
        Some(factory::verify_run(root)?)
    } else {
        None
    };
    let plan: Plan = load_json(root, "plan.json")?;
    ensure!((1..=1000).contains(&plan.tasks.len()), "invalid task count");
    let policy: Policy = load_json(root, "policy.json")?;
    let mut collector = Collector {
        root,
        logs: options.include_logs,
        metadata: options.metadata_only,
        remaining: 8 * 1024 * 1024,
        patches: BTreeMap::new(),
    };
    let mut seen = BTreeMap::new();
    let mut tasks = vec![];
    let mut attention = BTreeSet::new();
    let mut can_check = false;
    let mut recommended = None;
    let mut best = (false, false, false, 0_usize, false);
    for index in factory::topological(&plan)? {
        let task = &plan.tasks[index];
        ensure!(
            factory::valid_id(&task.id) && !seen.contains_key(&task.id),
            "invalid task identifier"
        );
        let stage = 1 + task.depends_on.iter().map(|id| seen[id]).max().unwrap_or(0);
        seen.insert(task.id.clone(), stage);
        let role = if task.is_check() {
            "check"
        } else if task.access == Some(Access::Read) {
            "review"
        } else if task.runtime == "fake" {
            "fixture"
        } else {
            "edit"
        };
        let task_map = verified.as_ref().map(|v| &v.tasks).unwrap_or(&info.tasks);
        let result = task_map
            .get(&task.id)
            .context("task missing from snapshot")?;
        let records = if complete {
            collector.history(task, result)?
        } else {
            vec![]
        };
        if let Some(record) = records.last() {
            for name in ["patch", "delta"] {
                if let Some(patch) = record[name]
                    .as_str()
                    .and_then(|hash| collector.patches.get(hash))
                {
                    for risk in patch["attention"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        attention.insert(risk.to_owned());
                    }
                    if patch["test_warnings"].as_u64().unwrap_or(0) > 0 {
                        attention.insert("tests".into());
                    }
                    if patch["hidden"] == "credentials" {
                        attention.insert("credentials".into());
                    }
                }
            }
            if record["verdict"]["escalate"] == true {
                attention.insert("review".into());
            }
            if record["verdict"]["pass"] == false {
                attention.insert("changes".into());
            }
        }
        let changed = result
            .patch_sha256
            .as_ref()
            .and_then(|s| collector.patches.get(s))
            .is_some_and(|p| p["bytes"] != 0);
        if role == "check" && result.status == "succeeded" {
            can_check = true;
        }
        let score = (
            matches!(result.status.as_str(), "failed" | "timed_out" | "running"),
            changed,
            result.status == "succeeded",
            result.inputs.len(),
            role == "check",
        );
        if recommended.is_none() || score > best {
            recommended = Some(&task.id);
            best = score;
        }
        tasks.push(json!({"id":task.id,"stage":stage,"role":role,"runtime":task.runtime,"depends_on":task.depends_on,
            "status":result.status,"duration":result.duration_seconds,"attempts":result.attempts,"history":records}));
    }
    if complete && !can_check {
        attention.insert("no_checks".into());
    }
    let start = info
        .started_at
        .or_else(|| info.events.first().map(|e| e.time))
        .unwrap_or(0.0);
    let events=info.events.iter().filter(|e|e.task.as_ref().is_none_or(|id|seen.contains_key(id)))
        .map(|e|json!({"event":e.event,"task":e.task,"status":e.status,"at":(e.time-start).max(0.0)})).collect::<Vec<_>>();
    let duration = info.events.last().map(|e| (e.time - start).max(0.0));
    let reason = if options.include_logs {
        info.error.as_deref().map(|s| field(s, root))
    } else {
        None
    };
    let isolation = policy
        .isolation
        .as_ref()
        .and_then(|v| v.get("backend"))
        .and_then(Value::as_str)
        .unwrap_or("local");
    let isolated = matches!(isolation, "sandbox" | "container");
    Ok(
        json!({"schema":1,"version":env!("CARGO_PKG_VERSION"),"status":info.status,"base":info.base,
        "verified":complete,"isolation":isolation,"sandbox":if complete{info.security_sandbox}else{isolated},
        "source_unchanged":info.source_unchanged,"supervisor_active":info.supervisor_active,"reason":reason,
        "started":start,"duration":duration,"events":events,"tasks":tasks,"recommended":recommended,"patches":collector.patches,
        "attention":attention,"metadata_only":options.metadata_only,"include_logs":options.include_logs,
        "workers":policy.workers,"run_timeout":policy.run_timeout,"max_attempts":policy.max_attempts}),
    )
}

pub fn inspect(options: Options, task: Option<String>, attempt: Option<usize>) -> Result<Value> {
    let data = snapshot(&options)?;
    let id = task
        .as_deref()
        .or_else(|| data["recommended"].as_str())
        .context("no task to review")?;
    let entry = data["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id)
        .context("unknown task")?;
    let history = entry["history"].as_array().unwrap();
    let record = match attempt {
        Some(n) => history.iter().find(|v| v["number"] == n),
        None => history.last(),
    }
    .context("no sealed result for this attempt. Use status to follow progress")?;
    let patch = record["patch"]
        .as_str()
        .and_then(|hash| data["patches"].get(hash));
    Ok(
        json!({"run_status":data["status"],"base":data["base"],"attention":data["attention"],
        "id":id,"role":entry["role"],"attempt":record,"changes":patch,"latest":history.last()==Some(record)}),
    )
}

pub fn print(value: &Value) {
    let record = &value["attempt"];
    println!(
        "{}  ·  {}  ·  #{}  ·  {}",
        value["id"].as_str().unwrap(),
        value["role"].as_str().unwrap(),
        record["number"],
        clean(record["status"].as_str().unwrap_or("?"))
    );
    print_attention(value);
    if let Some(hash) = record["patch"].as_str() {
        println!("  SHA-256    {hash}");
    }
    for key in ["report", "error", "stdout", "stderr"] {
        if let Some(text) = record[key].as_str() {
            println!("\n{}", clean(text));
        }
    }
    if let Some(text) = value["changes"]["text"].as_str() {
        println!("\n{}", clean(text));
    } else if let Some(reason) = value["changes"]["hidden"].as_str() {
        println!("  Patch hidden ({reason})");
    }
}
