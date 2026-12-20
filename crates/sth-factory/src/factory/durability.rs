//! State on disk is a recovery aid, never authorization to run an unreviewed plan.
use super::*;
use serde::de::DeserializeOwned;
use std::fs::TryLockError;

const METADATA: u64 = 32 * 1024 * 1024;
const PATCH: u64 = 16 * 1024 * 1024;

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn check_directory(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path)?.is_dir(),
        "{} must be a regular directory",
        path.display()
    );
    Ok(())
}

pub(super) fn regular(path: &Path) -> Result<()> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "{} must be a regular file",
        path.display()
    );
    Ok(())
}

/// Read a bounded regular file below a trusted directory. Reject links at
/// every path component, including the final one and the directory itself.
pub fn read_evidence(root: &Path, relative: &Path, limit: u64) -> Result<Vec<u8>> {
    let path = checked_file(root, relative)?;
    let mut bytes = vec![];
    File::open(&path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "{} exceeds the size limit",
        relative.display()
    );
    Ok(bytes)
}

fn checked_file(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for component in relative.components() {
        check_directory(&path)?;
        let Component::Normal(name) = component else {
            bail!("invalid evidence path")
        };
        path.push(name);
    }
    regular(&path)?;
    Ok(path)
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = read_evidence(
        path.parent().context("missing parent")?,
        Path::new(path.file_name().context("missing name")?),
        METADATA,
    )?;
    serde_json::from_slice(&bytes).with_context(|| format!("invalid JSON in {}", path.display()))
}

pub(super) struct RunLease {
    _lock: File,
}

impl RunLease {
    pub(super) fn acquire(output: &Path, new: bool) -> Result<Self> {
        let path = output.join("run.lock");
        if !new {
            regular(&path)?;
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(new)
            .open(&path)?;
        lock.try_lock()
            .context("another supervisor owns this run")?;
        Ok(Self { _lock: lock })
    }

    fn active(output: &Path) -> Result<bool> {
        let lock = checked_file(output, Path::new("run.lock"))?;
        let file = File::open(lock)?;
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }
}

/// Each reopening publishes the invalidated generation *before* scheduling
/// replacements. Never resurrect an obsolete pass after a supervisor crash.
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Progress {
    pub used: BTreeMap<String, usize>,
    pub feedback: BTreeMap<String, String>,
}

impl Progress {
    pub(super) fn save(&self, root: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(root.join("progress.json"))?;
        Ok(())
    }
    pub(super) fn load(root: &Path, plan: &Plan, policy: &Policy) -> Result<Self> {
        let progress: Self = read_json(&root.join("progress.json"))?;
        for (id, used) in &progress.used {
            ensure!(
                plan.tasks.iter().any(|task| task.id == *id) && *used < policy.max_attempts,
                "invalid attempt counter in checkpoint"
            );
        }
        Ok(progress)
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Setup {
    pub repo: PathBuf,
    pub base: String,
    pub fingerprint: String,
    pub started_at: f64,
    pub plan_sha256: String,
    pub policy_sha256: String,
}

pub(super) fn timestamp() -> Result<f64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64())
}

pub(super) fn stored_config(root: &Path) -> Result<(Plan, Policy, Setup)> {
    check_directory(root)?;
    let setup: Setup =
        read_json(&root.join("base.json")).context("run lacks a valid native checkpoint")?;
    let plan = read_evidence(root, Path::new("plan.json"), METADATA)?;
    let policy = read_evidence(root, Path::new("policy.json"), METADATA)?;
    ensure!(setup.plan_sha256 == digest(&plan), "stored plan changed");
    ensure!(
        setup.policy_sha256 == digest(&policy),
        "operator policy changed"
    );
    ensure!(
        setup.repo.is_absolute()
            && matches!(setup.base.len(), 40 | 64)
            && setup.base.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "invalid starting revision"
    );
    let plan: Plan = serde_json::from_slice(&plan)?;
    let policy: Policy = serde_json::from_slice(&policy)?;
    Ok((plan, policy, setup))
}

/// The CLI requires a separately supplied operator policy. A downloaded run
/// directory must never be treated as permission to execute its own commands.
pub fn resume_config(root: &Path, repo: &Path, approved: &Policy) -> Result<Plan> {
    let (plan, policy, setup) = stored_config(root)?;
    ensure!(
        setup.repo == repo.canonicalize()?,
        "this run belongs to another repository"
    );
    ensure!(
        serde_json::to_value(&policy)? == serde_json::to_value(approved)?,
        "approved policy differs from the original"
    );
    Ok(plan)
}

pub(super) fn task_file(
    root: &Path,
    id: &str,
    name: &str,
    expected: Option<&str>,
) -> Result<Vec<u8>> {
    ensure!(valid_id(id), "invalid task identifier");
    let bytes = read_evidence(root, &Path::new("tasks").join(id).join(name), PATCH)
        .with_context(|| format!("reading {id}/{name}"))?;
    ensure!(
        Some(digest(&bytes).as_str()) == expected,
        "{id}/{name} changed after execution"
    );
    Ok(bytes)
}

pub(super) fn validate_result(
    root: &Path,
    task: &Task,
    result: &TaskResult,
    parents: &BTreeMap<String, TaskResult>,
) -> Result<()> {
    ensure!(
        result.depends_on == task.depends_on && result.attempts > 0,
        "invalid result for {}",
        task.id
    );
    let mut inputs = BTreeMap::new();
    for parent in &task.depends_on {
        let value = parents.get(parent).context("missing prerequisite result")?;
        ensure!(
            value.status == "succeeded",
            "unsuccessful prerequisite {parent}"
        );
        inputs.extend(value.inputs.clone());
        inputs.insert(
            parent.clone(),
            value
                .delta_sha256
                .clone()
                .context("missing prerequisite digest")?,
        );
    }
    ensure!(
        inputs == result.inputs,
        "stale dependency snapshot for {}",
        task.id
    );
    task_file(
        root,
        &task.id,
        "delta.patch",
        result.delta_sha256.as_deref(),
    )?;
    task_file(
        root,
        &task.id,
        "changes.patch",
        result.patch_sha256.as_deref(),
    )?;
    if task.is_worker() {
        task_file(root, &task.id, "report.md", result.report_sha256.as_deref())?;
    }
    Ok(())
}

/// Verify task membership, recorded base, reports, both patch forms and the
/// complete chain of input digests. Checksums detect corruption, not forgery.
pub fn verify_run(root: &Path) -> Result<RunSummary> {
    let (plan, policy, setup) = stored_config(root)?;
    let summary: RunSummary = read_json(&root.join("summary.json"))?;
    ensure!(
        summary.base.as_ref() == Some(&setup.base),
        "summary refers to a different base"
    );
    ensure!(
        summary.tasks.len() == plan.tasks.len(),
        "task count changed"
    );
    check_directory(&root.join("tasks"))?;
    let mut seen = BTreeMap::new();
    for index in topological(&plan)? {
        let task = &plan.tasks[index];
        ensure!(valid_id(&task.id), "invalid task identifier");
        let result = summary
            .tasks
            .get(&task.id)
            .context("task missing from summary")?;
        let saved: TaskResult = read_json(&root.join("tasks").join(&task.id).join("result.json"))?;
        ensure!(
            serde_json::to_value(&saved)? == serde_json::to_value(result)?
                && saved.attempts <= policy.max_attempts,
            "result differs from summary for {}",
            task.id
        );
        if saved.status == "succeeded" {
            validate_result(root, task, &saved, &seen)?;
        } else if let Some(hash) = saved.report_sha256.as_deref() {
            task_file(root, &task.id, "report.md", Some(hash))?;
        }
        ensure!(
            seen.insert(task.id.clone(), saved).is_none(),
            "duplicate task in plan"
        );
    }
    if summary.status == "succeeded" {
        ensure!(
            summary.source_unchanged == Some(true)
                && seen.values().all(|v| v.status == "succeeded"),
            "inconsistent success claim"
        );
    }
    Ok(summary)
}

/// Retrieve only the exact, successful, cumulative change reviewed by a person.
pub fn verified_patch(root: &Path, id: &str) -> Result<Vec<u8>> {
    let summary = verify_run(root)?;
    let result = summary.tasks.get(id).context("unknown task")?;
    ensure!(result.status == "succeeded", "task {id} did not succeed");
    task_file(root, id, "changes.patch", result.patch_sha256.as_deref())
}

#[derive(Serialize)]
pub struct RunInfo {
    pub status: String,
    pub base: Option<String>,
    pub source_unchanged: Option<bool>,
    pub security_sandbox: bool,
    pub started_at: Option<f64>,
    pub supervisor_active: bool,
    pub tasks: BTreeMap<String, TaskResult>,
    pub events: Vec<FactoryEvent>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

fn recent_events(root: &Path, warnings: &mut Vec<String>) -> Result<Vec<FactoryEvent>> {
    let mut file = File::open(checked_file(root, Path::new("events.jsonl"))?)?;
    let limit = 2 * 1024 * 1024;
    let truncated = file.metadata()?.len() > limit;
    if truncated {
        file.seek(SeekFrom::End(-(limit as i64)))?;
        warnings.push("showing the last 2 MiB of events".into());
    }
    let mut bytes = vec![];
    file.take(limit).read_to_end(&mut bytes)?;
    let mut events = Vec::new();
    let mut malformed = false;
    for line in bytes
        .split(|byte| *byte == b'\n')
        .skip(usize::from(truncated))
    {
        if line.is_empty() {
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(event) => events.push(event),
            Err(_) => malformed = true,
        }
    }
    if malformed {
        warnings.push("skipped incomplete journal entries".into());
    }
    Ok(events)
}

/// Read-only snapshot. An old "running" event is not a live process.
pub fn inspect_run(root: &Path) -> Result<RunInfo> {
    check_directory(root)?;
    let plan: Plan = read_json(&root.join("plan.json"))?;
    let mut warnings = Vec::new();
    let events = recent_events(root, &mut warnings)?;
    let active = RunLease::active(root)?;
    let setup: Option<Setup> = if root.join("base.json").try_exists()? {
        Some(read_json(&root.join("base.json"))?)
    } else {
        None
    };
    let mut summary: RunSummary = if root.join("summary.json").try_exists()? {
        read_json(&root.join("summary.json"))?
    } else {
        let mut tasks: BTreeMap<_, _> = plan
            .tasks
            .iter()
            .map(|task| (task.id.clone(), TaskResult::stopped(task, "pending", None)))
            .collect();
        let mut paused = false;
        for event in &events {
            match event.event.as_str() {
                "paused" => paused = true,
                "resumed" | "run_resumed" => paused = false,
                _ => {}
            }
            if let Some(id) = &event.task
                && let Some(result) = tasks.get_mut(id)
            {
                if let Some(status) = &event.status {
                    result.status = status.clone();
                }
                if event.event == "started" {
                    result.attempts += 1;
                }
                if event.event == "finished" {
                    result.error = event.message.clone();
                }
            }
        }
        if !active {
            for task in tasks.values_mut().filter(|v| v.status == "running") {
                task.status = "interrupted".to_owned();
            }
        }
        RunSummary {
            status: if !active {
                "interrupted"
            } else if paused {
                "paused"
            } else {
                "running"
            }
            .into(),
            base: setup.as_ref().map(|s| s.base.clone()),
            source_unchanged: None,
            security_sandbox: false,
            tasks,
            error: None,
        }
    };
    Ok(RunInfo {
        status: summary.status,
        base: summary.base,
        source_unchanged: summary.source_unchanged,
        security_sandbox: summary.security_sandbox,
        supervisor_active: active,
        started_at: setup.map(|s| s.started_at),
        tasks: std::mem::take(&mut summary.tasks),
        events,
        error: summary.error,
        warnings,
    })
}
