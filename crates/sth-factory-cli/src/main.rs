//! STH Factory CLI. Paths and argv come from the operator, never from stdout.
mod demo;
mod handoff;
mod model;
mod project;
mod review;
mod web;
use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use sth_factory::factory::{self, Plan, Policy};

#[derive(Parser)]
#[command(
    name = "sth-factory",
    version,
    about = "From a Git commit to a reviewable patch, in isolated working copies.",
    after_help = "Try 'sth-factory demo'. No keys, service or model needed."
)]
struct Cli {
    /// Emit one machine-readable result on stdout. Progress stays on stderr.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Args, Debug)]
struct Project {
    /// Root of the source Git repository.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// Trusted operator directory containing plan.json and policy.json.
    #[arg(long)]
    config: PathBuf,
}

#[derive(Args, Debug)]
struct RunDir {
    /// Directory of an existing run.
    #[arg(long)]
    run_dir: PathBuf,
}

#[derive(Args, Debug, Default)]
struct Signals {
    /// Stop the run when this path exists. Ctrl-C also cancels it.
    #[arg(long)]
    cancel_file: Option<PathBuf>,
    /// Pause dispatch while this path exists. Running processes continue.
    #[arg(long)]
    pause_file: Option<PathBuf>,
    /// Write every event to stderr as one JSON line.
    #[arg(long)]
    events: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Run a self-contained shipping change with two writers, a retry and review.
    Demo {
        /// A new folder for the sample repository, plan, run and review.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    #[command(hide = true)]
    SampleWorker { mode: String },
    /// Prepare a plan and an editable policy without running project code.
    Init(project::Init),
    /// List advertised models on localhost. No inference and no project data.
    Models {
        #[arg(long,default_value_t=1234,value_parser=clap::value_parser!(u16).range(1..))]
        port: u16,
    },
    /// List local project STH items by ID, title and digest. Never prints the body.
    Library {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Check Git, test detection and optional runtimes, without calling a model.
    Doctor {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Validate tasks and show the dependency order, grants and budgets.
    Plan(Project),
    /// Execute a reviewed plan in a new directory outside the project.
    Run {
        #[command(flatten)]
        project: Project,
        #[arg(long)]
        output: PathBuf,
        #[command(flatten)]
        signals: Signals,
    },
    /// Recover an interrupted run with the original project and policy.
    Resume {
        #[command(flatten)]
        project: Project,
        #[command(flatten)]
        run: RunDir,
        #[command(flatten)]
        signals: Signals,
    },
    /// Show progress and the last observed task states.
    Status(RunDir),
    /// Check reports, patches, inputs and the final task records.
    Verify(RunDir),
    /// Inspect a cumulative patch, a verdict or an older attempt.
    Review {
        #[command(flatten)]
        options: review::Options,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        attempt: Option<usize>,
    },
    /// Create a self-contained HTML review in a new file.
    Report {
        #[command(flatten)]
        options: review::Options,
        #[arg(long)]
        output: PathBuf,
    },
    /// Watch one run on a read-only loopback URL until Ctrl-C.
    Serve {
        #[command(flatten)]
        options: review::Options,
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    /// Save a verified cumulative text patch to a new file.
    Export {
        #[command(flatten)]
        selection: handoff::Selection,
        #[arg(long)]
        output: PathBuf,
    },
    /// Commit a reviewed patch on a new local branch without switching or pushing.
    Branch(handoff::Branch),
    /// Local inference harness. Reads a v1 task request from stdin.
    Harness(model::Model),
}

fn new_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let path = std::path::absolute(path)?;
    let parent = path.parent().context("missing parent")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&path)
        .with_context(|| format!("cannot create {}, use a new file", path.display()))?;
    Ok(())
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    new_file(path, &serde_json::to_vec_pretty(value)?)
}

fn load_json<T: serde::de::DeserializeOwned>(dir: &Path, name: &str) -> Result<T> {
    let bytes = factory::read_evidence(dir, Path::new(name), 32 * 1024 * 1024)
        .with_context(|| format!("cannot read {name}"))?;
    serde_json::from_slice(&bytes).with_context(|| format!("invalid {name}"))
}

fn fresh_directory(path: &Path) -> Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path).with_context(|| {
        format!(
            "choose a new directory with an existing parent: {}",
            path.display()
        )
    })
}

fn install_interrupt(flag: Arc<AtomicBool>) -> Result<()> {
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;
    Ok(())
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\n' | '\t'))
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn run(project: Project, output: PathBuf, resume: bool, signals: Signals) -> Result<Value> {
    let (repo, _) = project::git_root(&project.repo)?;
    let prepared = project::Prepared::load(&repo, &project.config)?;
    if resume {
        let saved = factory::resume_config(&output, &repo, &prepared.policy)?;
        ensure!(
            serde_json::to_value(saved)? == serde_json::to_value(&prepared.plan)?,
            "reviewed plan differs from the original"
        );
    }
    let controls = prepared.controls()?;
    install_interrupt(controls.cancel.clone())?;
    let (sender, receiver) = mpsc::channel::<factory::FactoryEvent>();
    let status = controls.clone();
    let watch = move || {
        if signals.cancel_file.as_ref().is_some_and(|p| p.exists()) {
            status.cancel.store(true, Ordering::Relaxed);
        }
        status.pause.store(
            signals.pause_file.as_ref().is_some_and(|p| p.exists()),
            Ordering::Relaxed,
        );
    };
    watch();
    let journal = thread::spawn(move || {
        loop {
            watch();
            match receiver.recv_timeout(Duration::from_millis(75)) {
                Ok(event) if signals.events => eprintln!("{}", json!(event)),
                Ok(event) => {
                    let task = event.task.as_deref().unwrap_or("factory");
                    eprintln!(
                        "  {task:>14}  {} {}",
                        event.event,
                        event.status.as_deref().unwrap_or("")
                    );
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
    let outcome = if resume {
        factory::resume(&output, controls, sender)
    } else {
        factory::run_controlled(
            &repo,
            &output,
            prepared.plan,
            prepared.policy,
            controls,
            sender,
        )
    };
    journal
        .join()
        .map_err(|_| anyhow::anyhow!("could not collect progress"))?;
    let summary = outcome?;
    let completed = summary.base.is_some();
    let mut value = json!(summary);
    if completed {
        let report = review::snapshot(&review::Options {
            run: RunDir {
                run_dir: output.clone(),
            },
            include_logs: false,
            metadata_only: true,
        })?;
        value["attention"] = report["attention"].clone();
        value["verified"] = report["verified"].clone();
        value["recommended"] = report["recommended"].clone();
    }
    value["run_dir"] = json!(output);
    Ok(value)
}

fn list(values: &Value) -> String {
    values
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| {
            value
                .as_str()
                .map(clean)
                .unwrap_or_else(|| value.to_string())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn print_attention(value: &Value) {
    let attention = list(&value["attention"]);
    if !attention.is_empty() {
        println!("  Human review   {attention}");
    }
}

fn print_result(value: &Value, json_mode: bool) {
    if json_mode {
        println!("{value}");
        return;
    }
    if value["executed"] == false {
        println!("STH Factory  ·  preview  ·  no tasks executed");
        for field in ["repository", "base", "config"] {
            if let Some(text) = value[field].as_str() {
                println!("  {field:<14} {}", clean(text));
            }
        }
        if let Some(profiles) = value["profiles"].as_array() {
            println!(
                "  OS sandbox     {}",
                if value["sandbox_installed"] == true {
                    "tool found"
                } else {
                    "unavailable"
                }
            );
            for profile in profiles {
                println!(
                    "  {:<14} {}",
                    profile["provider"].as_str().unwrap_or("provider"),
                    profile["path"]
                        .as_str()
                        .map(clean)
                        .unwrap_or_else(|| "not found".into())
                );
            }
            if value["config_checked"] == true {
                println!("  Configuration  valid");
            }
            println!("  Accounts were not contacted.");
        }
        if let Some(models) = value["models"].as_array() {
            println!(
                "  127.0.0.1:{} · {} models · {} invalid entries skipped",
                value["port"],
                models.len(),
                value["skipped"]
            );
            for id in models.iter().filter_map(Value::as_str) {
                println!("  {}", clean(id));
            }
            println!("  Use --model ID with init. Listing does not test inference.");
            return;
        }
        if let Some(items) = value["references"].as_array() {
            println!(
                "  {} local STH items · pass --asset ID to init",
                items.len()
            );
            for item in items {
                if item["unavailable"] == true {
                    println!("  Skipped one invalid, oversized or potentially sensitive entry.");
                    continue;
                }
                println!(
                    "  {}  {}  {}  {}",
                    item["id"].as_str().unwrap_or("?"),
                    item["kind"].as_str().unwrap_or("?"),
                    item["sha256"]
                        .as_str()
                        .unwrap_or("?")
                        .get(..12)
                        .unwrap_or("?"),
                    clean(item["title"].as_str().unwrap_or(""))
                )
            }
            return;
        }
        if let Some(steps) = value["steps"].as_array() {
            let policy = &value["policy"];
            println!(
                "  Budget         workers ×{}, attempts/task ×{}, {}s per task, {}s total",
                policy["workers"],
                policy["max_attempts"],
                policy["task_timeout"],
                policy["run_timeout"]
            );
            println!(
                "  Isolation      {}",
                if policy["isolation"].is_null() {
                    "Git copies only".to_owned()
                } else {
                    policy["isolation"].to_string()
                }
            );
            for step in steps {
                let id = step["id"].as_str().unwrap_or("?");
                let runtime = step["runtime"].as_str().unwrap_or("?");
                let mut detail = vec![runtime.to_owned()];
                for key in ["agent", "command", "access"] {
                    if let Some(name) = step[key].as_str() {
                        detail.push(clean(name));
                    }
                }
                let assets = list(&step["assets"]);
                if !assets.is_empty() {
                    detail.push(format!("STH {assets}"));
                }
                let deps = list(&step["depends_on"]);
                if !deps.is_empty() {
                    detail.push(format!("after {deps}"));
                }
                println!("  {}  {id:<20} {}", step["stage"], detail.join(" · "));
            }
            for field in ["commands", "harnesses"] {
                if let Some(registry) = policy[field].as_object() {
                    for (id, argv) in registry {
                        println!("  {field}/{id}  {argv}");
                    }
                }
            }
            if !policy["sth"].is_null() {
                println!("  STH            {}", policy["sth"]);
            }
        } else if value["tests"].is_array() {
            println!("  Test command   {}", value["tests"]);
        } else {
            println!("  Test command   none detected");
        }
        if let Some(warning) = value["warning"].as_str() {
            println!("  {warning}");
        }
    } else if let Some(tasks) = value["tasks"].as_object() {
        println!(
            "STH Factory  ·  {}",
            clean(value["status"].as_str().unwrap_or("unknown"))
        );
        for (id, task) in tasks {
            println!(
                "  {:<22} {:<14} {:>5.1}s   ×{}",
                clean(id),
                clean(task["status"].as_str().unwrap_or("?")),
                task["duration_seconds"].as_f64().unwrap_or(0.0),
                task["attempts"]
            );
            if let Some(err) = task["error"].as_str() {
                println!("    {}", clean(err));
            }
        }
        if let Some(err) = value["error"].as_str() {
            println!("{}", clean(err));
        }
        if let Some(path) = value["run_dir"].as_str() {
            println!("  Run     {}", clean(path));
        }
        if let Some(path) = value["report"].as_str() {
            println!("  Report  {}", clean(path));
        }
        print_attention(value);
        if value["verified"] == true {
            println!("  Evidence verified against the recorded SHA-256 digests.");
        }
        if let Some(task) = value["recommended"].as_str() {
            println!("  Inspect task {task} with 'sth-factory review --run-dir <run>'.");
        }
    } else if value["integrity"] == "verified" {
        println!(
            "STH Factory  ·  {} tasks verified  ·  run {}",
            value["tasks_checked"],
            clean(value["run_status"].as_str().unwrap_or("?"))
        );
    } else if let Some(hash) = value["sha256"].as_str() {
        for key in ["report", "output", "branch", "commit", "run_status"] {
            if let Some(text) = value[key].as_str() {
                println!("  {key:<14} {}", clean(text));
            }
        }
        println!("  SHA-256        {hash}");
        if value["pushed"] == false {
            println!("  Branch created locally. Your current checkout is unchanged.");
        }
        if value["verified"] == false {
            println!("  Incomplete run. Use verify when the run finishes.");
        }
        print_attention(value);
        if value["test_warnings"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            println!("  Check tests    {}", value["test_warnings"]);
        }
    } else {
        println!("{}", serde_json::to_string_pretty(value).unwrap());
    }
}

fn execute(cli: Cli) -> Result<ExitCode> {
    let value = match cli.command {
        Action::SampleWorker { mode } => {
            demo::worker(&mode)?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Demo { output } => {
            let dest = output.unwrap_or_else(|| {
                std::env::temp_dir().join(format!("sth-factory-{}", uuid::Uuid::new_v4()))
            });
            let (project, dir) = demo::prepare(&dest)?;
            let mut value = run(project, dir.clone(), false, Signals::default())?;
            let result = web::report(review::Options::demo(dir), &dest.join("review.html"))?;
            value["report"] = result["report"].clone();
            value["report_sha256"] = result["sha256"].clone();
            value["attention"] = result["attention"].clone();
            value
        }
        Action::Harness(model) => {
            model.run()?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Init(options) => project::init(options)?,
        Action::Models { port } => model::models(port)?,
        Action::Library { repo } => project::library(&repo)?,
        Action::Doctor { repo, config } => project::doctor(&repo, config.as_deref())?,
        Action::Plan(project) => {
            let (repo, base) = project::git_root(&project.repo)?;
            let prepared = project::Prepared::load(&repo, &project.config)?;
            let mut value = prepared.describe()?;
            value["base"] = json!(base);
            value
        }
        Action::Run {
            project,
            output,
            signals,
        } => run(project, output, false, signals)?,
        Action::Resume {
            project,
            run: dir,
            signals,
        } => run(project, dir.run_dir, true, signals)?,
        Action::Status(run) => json!(factory::inspect_run(&run.run_dir)?),
        Action::Review {
            options,
            task,
            attempt,
        } => {
            let value = review::inspect(options, task, attempt)?;
            if !cli.json {
                review::print(&value);
                return Ok(ExitCode::SUCCESS);
            }
            value
        }
        Action::Report { options, output } => web::report(options, &output)?,
        Action::Serve { options, port } => {
            web::serve(options, port, cli.json)?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Export { selection, output } => handoff::export(selection, &output)?,
        Action::Branch(options) => handoff::branch(options)?,
        Action::Verify(run) => {
            let summary = factory::verify_run(&run.run_dir)?;
            json!({"integrity":"verified","run_status":summary.status,"tasks_checked":summary.tasks.len(),"base":summary.base})
        }
    };
    print_result(&value, cli.json);
    let failed = matches!(
        value["status"].as_str(),
        Some("failed" | "cancelled" | "timed_out" | "interrupted")
    );
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json_mode = cli.json;
    match execute(cli) {
        Ok(code) => code,
        Err(error) => {
            if json_mode {
                println!("{}", json!({"error":format!("{error:#}")}));
            } else {
                eprintln!("STH Factory · {}", clean(&format!("{error:#}")));
            }
            ExitCode::from(2)
        }
    }
}
