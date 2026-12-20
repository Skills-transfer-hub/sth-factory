use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use sth_factory::factory::{self, Controls, Plan, Policy, Task};

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn repo(root: &Path) -> PathBuf {
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("README.md"), "committed baseline\n").unwrap();
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Factory tests",
            "-c",
            "user.email=factory@example.invalid",
            "commit",
            "-qm",
            "fixture",
        ],
    );
    repo
}

fn task(id: &str, dependencies: &[&str], mode: Value) -> Task {
    Task {
        id: id.into(),
        runtime: "command".into(),
        depends_on: dependencies.iter().map(|value| (*value).into()).collect(),
        command: Some("worker".into()),
        agent: None,
        member: None,
        access: None,
        prompt: mode.to_string(),
        files: BTreeMap::new(),
        assets: vec![],
    }
}

fn fake(id: &str, dependencies: &[&str], filename: &str, content: &str) -> Task {
    let mut task = task(id, dependencies, Value::Null);
    task.runtime = "fake".into();
    task.command = None;
    if !filename.is_empty() {
        task.files.insert(filename.into(), content.into());
    }
    task
}

fn policy() -> Policy {
    let mut policy = Policy {
        task_timeout: 8.0,
        run_timeout: 40.0,
        ..Default::default()
    };
    policy.commands.insert(
        "worker".into(),
        vec![
            std::env::current_exe().unwrap().to_str().unwrap().into(),
            "--exact".into(),
            "worker_fixture".into(),
            "--ignored".into(),
            "--nocapture".into(),
        ],
    );
    policy
}

fn execute(repo: &Path, output: &Path, tasks: Vec<Task>, policy: Policy) -> factory::RunSummary {
    factory::run(
        repo,
        output,
        Plan { tasks },
        policy,
        Arc::new(AtomicBool::new(false)),
        mpsc::channel().0,
    )
    .unwrap()
}

#[test]
fn validates_dag_limits_and_unsupported_security_before_execution() {
    let mut plan = Plan {
        tasks: vec![
            fake("a", &[], "a.txt", "a"),
            fake("b", &["a"], "b.txt", "b"),
        ],
    };
    factory::validate(&plan, &policy()).unwrap();
    plan.tasks[0].depends_on.push("b".into());
    assert!(
        factory::validate(&plan, &policy())
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    plan.tasks[0].depends_on = vec!["missing".into()];
    assert!(factory::validate(&plan, &policy()).is_err());
    plan.tasks[0].depends_on.clear();
    plan.tasks[0].files.insert("../escape".into(), "no".into());
    assert!(factory::validate(&plan, &policy()).is_err());
    plan.tasks[0].files.remove("../escape");
    plan.tasks[0].assets.push("unimplemented-bridge".into());
    assert!(factory::validate(&plan, &policy()).is_err());
    plan.tasks[0].assets.clear();
    let mut policy = policy();
    policy.isolation = Some(json!({"backend":"container"}));
    assert!(factory::validate(&plan, &policy).is_err());
    policy.isolation = None;
    policy.max_attempts = 6;
    assert!(factory::validate(&plan, &policy).is_err());
    policy.max_attempts = 0;
    assert!(factory::validate(&plan, &policy).is_err());
    policy.max_attempts = 1;
    policy.task_timeout = f64::NAN;
    assert!(factory::validate(&plan, &policy).is_err());
    policy.task_timeout = 5.0;
    policy
        .commands
        .insert("bad".into(), vec!["relative".into()]);
    assert!(factory::validate(&plan, &policy).is_err());
}

#[test]
fn parallel_workers_compose_patches_and_independent_validation_preserves_human_edits() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    fs::write(repo.join("README.md"), "human work\n").unwrap();
    fs::write(repo.join("human.txt"), "not committed\n").unwrap();
    let before = git(&repo, &["status", "--porcelain"]);
    let output = root.path().join("run");
    let tasks = vec![
        task(
            "a",
            &[],
            json!({"mode":"parallel","shared":root.path(),"peer":"b","filename":"a.txt","content":"2"}),
        ),
        task(
            "b",
            &[],
            json!({"mode":"parallel","shared":root.path(),"peer":"a","filename":"b.txt","content":"3"}),
        ),
        task("verify", &["a", "b"], json!({"mode":"verify"})),
    ];
    let summary = execute(&repo, &output, tasks, policy());
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    assert_eq!(summary.source_unchanged, Some(true));
    assert!(!summary.security_sandbox);
    assert_eq!(
        fs::read_to_string(repo.join("README.md")).unwrap(),
        "human work\n"
    );
    assert_eq!(git(&repo, &["status", "--porcelain"]), before);
    assert!(!repo.join("a.txt").exists());
    let patch = fs::read_to_string(output.join("tasks/verify/changes.patch")).unwrap();
    assert!(patch.contains("a.txt") && patch.contains("b.txt"));
    assert!(
        fs::read(output.join("tasks/verify/delta.patch"))
            .unwrap()
            .is_empty()
    );
    assert!(
        summary
            .tasks
            .values()
            .all(|result| result.patch_sha256.as_ref().unwrap().len() == 64)
    );
    let events: Vec<Value> = fs::read_to_string(output.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.first().unwrap()["event"], "run_started");
    assert_eq!(events.last().unwrap()["event"], "run_finished");
    let first_finish = events
        .iter()
        .position(|event| event["event"] == "finished")
        .unwrap();
    assert_eq!(
        events[..first_finish]
            .iter()
            .filter(|event| event["event"] == "started")
            .count(),
        2
    );
    let parsed: factory::RunSummary =
        serde_json::from_slice(&fs::read(output.join("summary.json")).unwrap()).unwrap();
    assert_eq!(parsed.base, summary.base);
}

#[test]
fn transitive_dependencies_apply_each_increment_once_and_conflicts_fail() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let summary = execute(
        &repo,
        &root.path().join("transitive"),
        vec![
            fake("a", &[], "a.txt", "a"),
            fake("b", &["a"], "b.txt", "b"),
            fake("c", &["a", "b"], "c.txt", "c"),
        ],
        policy(),
    );
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    let summary = execute(
        &repo,
        &root.path().join("conflict"),
        vec![
            fake("a", &[], "shared.txt", "a"),
            fake("b", &[], "shared.txt", "b"),
            fake("join", &["a", "b"], "", ""),
            fake("child", &["join"], "no.txt", "no"),
        ],
        policy(),
    );
    assert_eq!(summary.status, "failed");
    assert_eq!(summary.tasks["join"].status, "failed");
    assert_eq!(summary.tasks["child"].status, "blocked");
    assert_eq!(summary.source_unchanged, Some(true));
}

#[test]
fn existing_output_and_source_output_are_refused_without_overwrite() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let output = root.path().join("existing");
    fs::create_dir(&output).unwrap();
    fs::write(output.join("keep"), "human data").unwrap();
    for output in [&output, &repo.join("inside")] {
        assert!(
            factory::run(
                &repo,
                output,
                Plan {
                    tasks: vec![fake("a", &[], "a", "a")]
                },
                policy(),
                Arc::new(AtomicBool::new(false)),
                mpsc::channel().0
            )
            .is_err()
        );
    }
    assert_eq!(
        fs::read_to_string(output.join("keep")).unwrap(),
        "human data"
    );
    assert!(!repo.join("inside").exists());
}

#[test]
fn failed_runtime_blocks_dependents_and_output_is_strictly_bounded() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let output = root.path().join("bounded");
    let mut limits = policy();
    limits.max_output_bytes = 4096;
    let summary = execute(
        &repo,
        &output,
        vec![
            task("flood", &[], json!({"mode":"flood"})),
            fake("child", &["flood"], "no.txt", "no"),
        ],
        limits,
    );
    assert_eq!(summary.tasks["flood"].status, "failed", "{summary:#?}");
    assert_eq!(summary.tasks["child"].status, "blocked");
    let bytes = fs::metadata(output.join("tasks/flood/runtime.stdout"))
        .unwrap()
        .len()
        + fs::metadata(output.join("tasks/flood/runtime.stderr"))
            .unwrap()
            .len();
    assert!(bytes <= 4096);
    let summary = execute(
        &repo,
        &root.path().join("nonzero"),
        vec![
            task("failure", &[], json!({"mode":"failure"})),
            fake("child", &["failure"], "no.txt", "no"),
        ],
        policy(),
    );
    assert_eq!(summary.tasks["failure"].status, "failed");
    assert_eq!(summary.tasks["child"].status, "blocked");
}

#[test]
fn timeout_and_cancellation_terminate_process_descendants() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let output = root.path().join("cancel");
    let marker = root.path().join("should-not-exist");
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let run_repo = repo.clone();
    let run_output = output.clone();
    let run_marker = marker.clone();
    let worker = thread::spawn(move || {
        factory::run(
            &run_repo,
            &run_output,
            Plan {
                tasks: vec![
                    task(
                        "slow",
                        &[],
                        json!({"mode":"spawn_child","marker":run_marker}),
                    ),
                    fake("child", &["slow"], "no.txt", "no"),
                ],
            },
            policy(),
            worker_cancel,
            mpsc::channel().0,
        )
        .unwrap()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !output.join("worktrees/slow/spawned").exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        thread::sleep(Duration::from_millis(20));
    }
    cancel.store(true, Ordering::Relaxed);
    let summary = worker.join().unwrap();
    assert_eq!(summary.tasks["slow"].status, "cancelled", "{summary:#?}");
    assert_eq!(summary.tasks["child"].status, "blocked");
    assert_eq!(summary.source_unchanged, None);
    thread::sleep(Duration::from_millis(1600));
    assert!(!marker.exists(), "descendant survived cancellation");
    let mut limits = policy();
    limits.task_timeout = 0.5;
    let summary = execute(
        &repo,
        &root.path().join("timeout"),
        vec![task("slow", &[], json!({"mode":"sleep"}))],
        limits,
    );
    assert_eq!(summary.tasks["slow"].status, "timed_out", "{summary:#?}");
}

#[test]
#[ignore = "subprocess fixture, executed by the workflow tests"]
fn worker_fixture() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let request: Value = serde_json::from_str(&input).unwrap();
    assert_eq!(request["protocol_version"], 1);
    assert!(request["sth"].is_null());
    assert!(request["trust"].as_str().unwrap().contains("untrusted"));
    let mode: Value = serde_json::from_str(request["task"]["prompt"].as_str().unwrap()).unwrap();
    match mode["mode"].as_str().unwrap() {
        "parallel" => {
            let shared = Path::new(mode["shared"].as_str().unwrap());
            fs::write(
                shared.join(request["task"]["id"].as_str().unwrap()),
                "ready",
            )
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !shared.join(mode["peer"].as_str().unwrap()).exists() {
                assert!(
                    Instant::now() < deadline,
                    "tasks did not execute concurrently"
                );
                thread::sleep(Duration::from_millis(10));
            }
            fs::write(
                mode["filename"].as_str().unwrap(),
                mode["content"].as_str().unwrap(),
            )
            .unwrap();
        }
        "verify" => {
            assert_eq!(
                fs::read_to_string("README.md").unwrap(),
                "committed baseline\n"
            );
            assert!(!Path::new("human.txt").exists());
            let a: i32 = fs::read_to_string("a.txt").unwrap().parse().unwrap();
            let b: i32 = fs::read_to_string("b.txt").unwrap().parse().unwrap();
            assert_eq!(a + b, 5);
        }
        "flood" => {
            let _ = std::io::stdout().write_all(&vec![b'x'; 1_000_000]);
        }
        "failure" => std::process::exit(7),
        "check" => {
            let drafts: Vec<&str> = mode["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|file| file.as_str().unwrap())
                .filter(|file| fs::read_to_string(file).unwrap() != "fixed\n")
                .collect();
            for file in &drafts {
                println!("{file} is still a draft");
            }
            if !drafts.is_empty() {
                std::process::exit(1);
            }
        }
        "flaky" => {
            let marker = Path::new(mode["shared"].as_str().unwrap()).join("flaky-attempted");
            if marker.exists() {
                fs::write("flaky.txt", "second attempt\n").unwrap();
            } else {
                fs::write(marker, "first").unwrap();
                eprintln!("first attempt fails");
                std::process::exit(3);
            }
        }
        "environment" => {
            let seen: BTreeMap<&str, Option<String>> = [
                "HOME",
                "RUSTUP_HOME",
                "CARGO_HOME",
                "USERPROFILE",
                "TEMP",
                "TMP",
                "TMPDIR",
                "GIT_TEMPLATE_DIR",
                "STH_USER_CONFIG_DIR",
            ]
            .into_iter()
            .map(|name| (name, std::env::var(name).ok()))
            .collect();
            fs::write(
                Path::new(mode["shared"].as_str().unwrap()).join("environment.json"),
                serde_json::to_vec(&seen).unwrap(),
            )
            .unwrap();
        }
        "sandboxed" => {
            let escaped = Path::new(mode["shared"].as_str().unwrap()).join("escaped");
            let home = Path::new(mode["operator_home"].as_str().unwrap());
            let report = json!({
                "network": std::net::TcpStream::connect(mode["listener"].as_str().unwrap()).is_ok(),
                "wrote_outside": fs::write(&escaped, "out").is_ok(),
                "private_scratch": tempfile::tempfile().is_ok(),
                "read_run": fs::read(mode["run_file"].as_str().unwrap()).is_ok(),
                "home_entries": fs::read_dir(home).ok().map(|entries| entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()),
            });
            fs::write("inside.txt", "written in the worktree\n").unwrap();
            println!("SANDBOX-REPORT {report}");
        }
        "sleep" => thread::sleep(Duration::from_secs(10)),
        "spawn_child" => {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "child_fixture", "--ignored", "--nocapture"])
                .env("STH_TEST_MARKER", mode["marker"].as_str().unwrap())
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            fs::write("spawned", "yes").unwrap();
            thread::sleep(Duration::from_secs(10));
            child.wait().unwrap();
        }
        other => panic!("unknown fixture {other}"),
    }
}

#[test]
fn checks_reuse_the_operator_rust_toolchains_instead_of_downloading_them_again() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let shared = root.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let summary = execute(
        &repo,
        &root.path().join("run"),
        vec![task(
            "check",
            &[],
            json!({"mode":"environment","shared":shared}),
        )],
        policy(),
    );
    assert_eq!(summary.status, "succeeded", "{summary:?}");
    let seen: BTreeMap<String, Option<String>> =
        serde_json::from_slice(&fs::read(shared.join("environment.json")).unwrap()).unwrap();
    for key in [
        "HOME",
        "USERPROFILE",
        "TEMP",
        "TMP",
        "TMPDIR",
        "GIT_TEMPLATE_DIR",
        "STH_USER_CONFIG_DIR",
    ] {
        let path = seen[key].as_ref().unwrap();
        assert!(Path::new(path).is_absolute());
        assert!(
            !path.starts_with(r"\\?\"),
            "{key} must be readable by external tools"
        );
    }
    assert_eq!(seen["TMP"], seen["TEMP"]);
    assert_eq!(seen["TMPDIR"], seen["TEMP"]);
    let home = directories::BaseDirs::new()
        .unwrap()
        .home_dir()
        .to_path_buf();
    assert_ne!(
        seen["HOME"].as_deref().map(Path::new),
        Some(home.as_path()),
        "a check keeps its private home"
    );
    for (name, folder) in [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")] {
        let expected = std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(folder));
        assert_eq!(
            seen[name].as_deref().map(PathBuf::from),
            expected.is_dir().then_some(expected),
            "{name} must point at the operator's toolchains when they exist"
        );
    }
}

/// The sandbox program can run here. CI sets STH_REQUIRE_SANDBOX so that a missing
/// sandbox fails the test instead of skipping it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn sandbox_available() -> bool {
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        (
            "/usr/bin/sandbox-exec",
            &["-p", "(version 1)(allow default)", "/usr/bin/true"],
        )
    } else {
        (
            "bwrap",
            &["--ro-bind", "/", "/", "--unshare-all", "/bin/true"],
        )
    };
    let works = Command::new(program)
        .args(args)
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    assert!(
        works || std::env::var_os("STH_REQUIRE_SANDBOX").is_none(),
        "{program} cannot run on this machine"
    );
    if !works {
        eprintln!("skipped: {program} cannot run on this machine");
    }
    works
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn sandboxed_checks_keep_their_worktree_and_reach_nothing_else() {
    if !sandbox_available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let shared = fs::canonicalize(root.path()).unwrap().join("shared");
    fs::create_dir(&shared).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let operator_home = directories::BaseDirs::new()
        .unwrap()
        .home_dir()
        .to_path_buf();
    let output = root.path().join("run");
    let mut policy = policy();
    policy.isolation = Some(json!({"backend":"sandbox"}));
    let summary = execute(
        &repo,
        &output,
        vec![task(
            "check",
            &[],
            json!({
                "mode":"sandboxed",
                "shared":shared,
                "listener":listener.local_addr().unwrap().to_string(),
                "run_file":shared.with_file_name("run").join("plan.json"),
                "operator_home":operator_home,
            }),
        )],
        policy,
    );
    assert_eq!(summary.status, "succeeded", "{summary:?}");
    assert!(summary.security_sandbox);
    assert!(summary.tasks["check"].security_sandbox);
    let output = fs::canonicalize(&output).unwrap();
    let stdout = fs::read_to_string(output.join("tasks/check/runtime.stdout")).unwrap();
    let report: Value = serde_json::from_str(
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("SANDBOX-REPORT "))
            .unwrap_or_else(|| panic!("no report in {stdout}")),
    )
    .unwrap();
    assert_eq!(report["network"], false, "{report}");
    assert_eq!(report["private_scratch"], true, "{report}");
    assert_eq!(report["read_run"], false, "{report}");
    assert!(
        !shared.join("escaped").exists(),
        "a write outside the worktree reached the host: {report}"
    );
    // The home is hidden: only the folders bound back for the check can show.
    let mut visible: Vec<String> = [".rustup", ".cargo"].map(str::to_owned).to_vec();
    for path in [std::env::current_exe().unwrap(), output.clone()] {
        if let Ok(inside) = path.strip_prefix(&operator_home)
            && let Some(first) = inside.components().next()
        {
            visible.push(first.as_os_str().to_string_lossy().into_owned());
        }
    }
    for entry in report["home_entries"].as_array().into_iter().flatten() {
        assert!(
            visible.contains(&entry.as_str().unwrap().to_owned()),
            "{entry} of the operator's home is visible in the sandbox: {report}"
        );
    }
    let patch = fs::read_to_string(output.join("tasks/check/changes.patch")).unwrap();
    assert!(patch.contains("written in the worktree"), "{patch}");
}

#[test]
fn a_sandbox_is_refused_where_it_does_not_exist_before_anything_runs() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let mut policy = policy();
    policy.isolation = Some(json!({"backend":"sandbox","network":"maybe"}));
    let error = factory::run(
        &repo,
        &root.path().join("run"),
        Plan {
            tasks: vec![task("check", &[], json!({"mode":"failure"}))],
        },
        policy,
        Arc::new(AtomicBool::new(false)),
        mpsc::channel().0,
    )
    .unwrap_err();
    assert!(error.to_string().contains("network"), "{error:#}");
    assert!(
        !root.path().join("run").exists(),
        "nothing is created for a refused policy"
    );
}

#[test]
#[ignore = "descendant fixture"]
fn child_fixture() {
    thread::sleep(Duration::from_millis(1500));
    fs::write(std::env::var_os("STH_TEST_MARKER").unwrap(), "survived").unwrap();
}

fn events(output: &Path) -> Vec<Value> {
    fs::read(output.join("events.jsonl"))
        .unwrap()
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect()
}

#[test]
fn bounded_retries_use_fresh_worktrees_keep_failed_evidence_and_never_retry_cancellation() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let mut limits = policy();
    limits.max_attempts = 2;
    let shared = root.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let output = root.path().join("flaky");
    let summary = execute(
        &repo,
        &output,
        vec![
            task("flaky", &[], json!({"mode":"flaky","shared":shared})),
            fake("child", &["flaky"], "after.txt", "ok"),
        ],
        limits.clone(),
    );
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    assert_eq!(summary.tasks["flaky"].attempts, 2);
    assert_eq!(summary.tasks["child"].status, "succeeded");
    assert!(output.join("tasks/flaky/attempt-1/runtime.stderr").exists());
    assert!(
        fs::read_to_string(output.join("tasks/flaky/attempt-1/runtime.stderr"))
            .unwrap()
            .contains("first attempt fails")
    );
    assert!(
        fs::read_to_string(output.join("tasks/flaky/changes.patch"))
            .unwrap()
            .contains("second attempt")
    );
    let journal = events(&output);
    assert_eq!(
        journal.iter().filter(|e| e["event"] == "retrying").count(),
        1
    );
    assert_eq!(
        journal
            .iter()
            .filter(|e| e["event"] == "finished" && e["task"] == "flaky")
            .count(),
        1
    );
    let mut exhausted = policy();
    exhausted.max_attempts = 3;
    let output = root.path().join("exhausted");
    let summary = execute(
        &repo,
        &output,
        vec![task("failure", &[], json!({"mode":"failure"}))],
        exhausted,
    );
    assert_eq!(summary.tasks["failure"].status, "failed");
    assert_eq!(summary.tasks["failure"].attempts, 3);
    assert!(output.join("tasks/failure/attempt-1").is_dir());
    assert!(output.join("tasks/failure/attempt-2").is_dir());
    assert!(output.join("tasks/failure/runtime.stderr").exists());
    let mut once = policy();
    once.max_attempts = 6;
    assert!(
        factory::validate(
            &Plan {
                tasks: vec![fake("x", &[], "x", "x")]
            },
            &once
        )
        .is_err()
    );
    let mut timeout = policy();
    timeout.max_attempts = 3;
    timeout.task_timeout = 0.5;
    let output = root.path().join("timeout");
    let summary = execute(
        &repo,
        &output,
        vec![task("slow", &[], json!({"mode":"sleep"}))],
        timeout,
    );
    assert_eq!(summary.tasks["slow"].status, "timed_out");
    assert_eq!(
        summary.tasks["slow"].attempts, 1,
        "timeouts are not retried"
    );
}

#[test]
fn pause_stops_new_tasks_until_resumed_and_is_journaled() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let output = root.path().join("paused");
    let controls = Controls::default();
    controls.pause.store(true, Ordering::Relaxed);
    let worker_controls = controls.clone();
    let run_repo = repo.clone();
    let run_output = output.clone();
    let worker = thread::spawn(move || {
        factory::run_controlled(
            &run_repo,
            &run_output,
            Plan {
                tasks: vec![
                    fake("a", &[], "a.txt", "a"),
                    fake("b", &["a"], "b.txt", "b"),
                ],
            },
            policy(),
            worker_controls,
            mpsc::channel().0,
        )
        .unwrap()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !output.join("events.jsonl").exists()
        || !events(&output).iter().any(|e| e["event"] == "paused")
    {
        assert!(Instant::now() < deadline, "pause was not journaled");
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    assert!(
        events(&output).iter().all(|e| e["event"] != "started"),
        "no task starts while paused"
    );
    controls.pause.store(false, Ordering::Relaxed);
    let summary = worker.join().unwrap();
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    let names: Vec<String> = events(&output)
        .iter()
        .map(|e| e["event"].as_str().unwrap().to_owned())
        .collect();
    let paused = names.iter().position(|n| n == "paused").unwrap();
    let resumed = names.iter().position(|n| n == "resumed").unwrap();
    let first_start = names.iter().position(|n| n == "started").unwrap();
    assert!(paused < resumed && resumed < first_start, "{names:?}");
}

#[test]
fn resume_keeps_succeeded_patches_reruns_incomplete_tasks_and_refuses_changed_sources() {
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let shared = root.path().join("shared");
    fs::create_dir(&shared).unwrap();
    let output = root.path().join("interrupted");
    let summary = execute(
        &repo,
        &output,
        vec![
            fake("a", &[], "a.txt", "a"),
            task("b", &["a"], json!({"mode":"flaky","shared":shared})),
            fake("c", &["b"], "c.txt", "c"),
        ],
        policy(),
    );
    assert_eq!(summary.tasks["b"].status, "failed");
    assert_eq!(summary.tasks["c"].status, "blocked");
    assert!(
        factory::resume(&output, Controls::default(), mpsc::channel().0).is_err(),
        "finished runs are not resumed"
    );
    // Emulate a host crash after `a` succeeded: no summary, `b` half done with a stale worktree, `c` never started.
    fs::remove_file(output.join("summary.json")).unwrap();
    fs::remove_file(output.join("tasks/b/result.json")).unwrap();
    fs::remove_dir_all(output.join("tasks/c")).unwrap();
    assert!(output.join("worktrees/b").exists());
    let kept = fs::read(output.join("tasks/a/result.json")).unwrap();
    let kept_patch = fs::read(output.join("tasks/a/delta.patch")).unwrap();
    let (sender, receiver) = mpsc::channel();
    let resumed = factory::resume(&output, Controls::default(), sender).unwrap();
    assert_eq!(resumed.status, "succeeded", "{resumed:#?}");
    assert_eq!(resumed.tasks["a"].attempts, 1);
    assert_eq!(
        fs::read(output.join("tasks/a/result.json")).unwrap(),
        kept,
        "a was not replayed"
    );
    assert_eq!(
        fs::read(output.join("tasks/a/delta.patch")).unwrap(),
        kept_patch
    );
    assert!(
        fs::read_to_string(output.join("tasks/c/changes.patch"))
            .unwrap()
            .contains("a.txt"),
        "c composes the kept patch of a"
    );
    let live: Vec<String> = receiver.try_iter().map(|e| e.event).collect();
    assert_eq!(live.first().map(String::as_str), Some("run_resumed"));
    assert!(!live.iter().any(|e| e == "run_started"));
    let journal = events(&output);
    assert!(
        journal
            .iter()
            .filter(|e| e["event"] == "started" && e["task"] == "a")
            .count()
            == 1
    );
    assert!(output.join("summary.json").exists());
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");

    let output = root.path().join("changed");
    let summary = execute(
        &repo,
        &output,
        vec![task("b", &[], json!({"mode":"failure"}))],
        policy(),
    );
    assert_eq!(summary.status, "failed");
    fs::remove_file(output.join("summary.json")).unwrap();
    fs::write(repo.join("README.md"), "human edit after start\n").unwrap();
    let error = factory::resume(&output, Controls::default(), mpsc::channel().0).unwrap_err();
    assert!(error.to_string().contains("changed"), "{error}");
    assert!(!output.join("summary.json").exists());
}

#[cfg(unix)]
#[test]
fn agent_tasks_run_the_selected_cli_connection_with_the_user_account() {
    use sth_factory::{
        providers::{CliAuth, CliProfile, CliProvider, RuntimeSpec},
        team,
    };
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let script = root.path().join("fake-cli.sh");
    fs::write(
        &script,
        "if [ \"$1\" = -p ] && [ \"$2\" != --output-format ]; then prompt=\"$2\"; else prompt=$(cat); fi\n\
         case \"$prompt\" in *FAIL*) echo refused >&2; exit 3;; esac\n\
         case \"$prompt\" in *EXPIRED*) printf '{\"type\":\"result\",\"is_error\":true,\"result\":\"Failed to authenticate. Run `claude auth login` to sign in again\"}\\n'; exit 1;; esac\n\
         case \"$*\" in *--tools*) printf '%s\\n' \"$*\"; printf '{\"result\":\"%s\"}\\n' \"$(printf '%s\\n' \"$prompt\" | tail -n 1)\"; exit 0;; esac\n\
         mkdir -p .sth-evidence && printf png > .sth-evidence/proof.png && printf x > .sth-evidence/notes.txt && ln -s /etc/hosts .sth-evidence/link.png\n\
         printf '%s\\n' \"$*\" > args.txt\n\
         printf '%s\\n' \"$HOME\" > home.txt\n\
         printf '%s\\n' \"$prompt\" | tail -n 1 > answer.txt\n\
         case \"$*\" in *'--permission-mode auto'*) case \"$prompt\" in *MANUAL*) mode=default;; *) mode=auto;; esac;\n\
         printf '{\"type\":\"system\",\"subtype\":\"init\",\"permissionMode\":\"%s\"}\\n' \"$mode\";; esac\n\
         printf '{\"result\":\"%s\"}\\n' \"$(cat answer.txt)\"\n",
    )
    .unwrap();
    let agent = |provider| factory::Agent {
        profile: CliProfile {
            id: "conn".into(),
            label: "Fake".into(),
            provider,
            runtime: RuntimeSpec::Node {
                interpreter: "/bin/sh".into(),
                entrypoint: script.clone(),
            },
            auth: CliAuth::ExistingCli,
            model: Some("chosen-model".into()),
        },
        secrets: None,
    };
    let agents: BTreeMap<String, factory::Agent> = [
        ("claude".to_string(), agent(CliProvider::Claude)),
        ("kimi".to_string(), agent(CliProvider::Kimi)),
    ]
    .into();
    let job = |id: &str, agent: &str, prompt: &str, depends: &[&str]| Task {
        id: id.into(),
        runtime: "agent".into(),
        depends_on: depends.iter().map(|d| (*d).into()).collect(),
        prompt: prompt.into(),
        command: None,
        agent: Some(agent.into()),
        member: None,
        access: None,
        files: BTreeMap::new(),
        assets: vec![],
    };
    let by_member = |id: &str, member: &str, prompt: &str| Task {
        agent: None,
        member: Some(member.into()),
        ..job(id, "", prompt, &[])
    };
    let mut plan = Plan {
        tasks: vec![
            job("by-claude", "claude", "Say forty-two", &[]),
            job("by-kimi", "kimi", "Say seven", &[]),
            job("refused", "claude", "FAIL now", &[]),
            job("after", "claude", "never runs", &["refused"]),
            job("expired", "claude", "EXPIRED login", &[]),
            by_member("by-reviewer", "relecteur", "Review prix.js"),
            by_member("by-runner", "lanceur", "Run the tests"),
            by_member("manual", "lanceur", "MANUAL fallback"),
        ],
    };
    let members = [
        team::parse(
            "relecteur",
            "---\nname: relecteur\ndescription: Relit un changement\ncli: claude\naccess: read\n---\nSignale chaque bug avec fichier:ligne.\n",
        )
        .unwrap(),
        team::parse(
            "lanceur",
            "---\nname: lanceur\ndescription: Lance les tests\ncli: claude\naccess: commands\n---\nLance la commande demandée.\n",
        )
        .unwrap(),
    ];
    let mut unresolved = plan.clone();
    assert!(
        team::assign(&mut unresolved, &members, |_| None)
            .unwrap_err()
            .to_string()
            .contains("Add a Claude connection")
    );
    team::assign(&mut plan, &members, |cli| {
        (cli == CliProvider::Claude).then(|| "claude".to_string())
    })
    .unwrap();
    assert_eq!(plan.tasks[4].agent.as_deref(), Some("claude"));
    let mut twice = plan.clone();
    assert!(team::assign(&mut twice, &members, |_| Some("claude".into())).is_err());
    let output = root.path().join("run");
    let summary = factory::run_controlled(
        &repo,
        &output,
        plan.clone(),
        Policy {
            max_attempts: 3,
            ..Policy::default()
        },
        Controls {
            agents: Arc::new(agents),
            ..Controls::default()
        },
        mpsc::channel().0,
    )
    .unwrap();
    assert_eq!(summary.tasks["by-claude"].status, "succeeded");
    assert_eq!(summary.tasks["by-kimi"].status, "succeeded");
    assert_eq!(summary.tasks["by-reviewer"].status, "succeeded");
    assert_eq!(summary.tasks["refused"].status, "failed");
    assert!(
        summary.tasks["refused"]
            .error
            .as_ref()
            .unwrap()
            .contains("refused")
    );
    assert_eq!(summary.tasks["after"].status, "blocked");
    assert_eq!(
        summary.tasks["expired"].attempts, 1,
        "an expired login is not retried"
    );
    let expired = summary.tasks["expired"].error.as_deref().unwrap();
    assert!(
        expired.contains("Failed to authenticate. Run `claude auth login`"),
        "{expired}"
    );
    assert_eq!(summary.tasks["by-runner"].status, "succeeded");
    assert_eq!(summary.tasks["manual"].status, "failed");
    assert_eq!(summary.tasks["refused"].attempts, 3);
    assert_eq!(summary.tasks["manual"].attempts, 1);
    assert!(
        summary.tasks["manual"]
            .error
            .as_ref()
            .unwrap()
            .contains("default mode with model unknown, not in auto mode")
    );
    assert_eq!(summary.source_unchanged, Some(true));
    let read = |task: &str, file: &str| {
        fs::read_to_string(output.join("worktrees").join(task).join(file)).unwrap()
    };
    assert_eq!(read("by-claude", "answer.txt"), "Say forty-two\n");
    assert_eq!(read("by-kimi", "answer.txt"), "Say seven\n");
    assert!(
        read("by-claude", "args.txt")
            .starts_with("-p --output-format json --permission-mode acceptEdits")
    );
    assert!(read("by-claude", "args.txt").contains("--model chosen-model"));
    assert!(!read("by-claude", "args.txt").contains("--tools"));
    assert!(
        read("by-claude", "args.txt")
            .contains("--settings {\"permissions\":{\"deny\":[\"Read(**/.env)\"")
    );
    assert!(fs::read_to_string(output.join("tasks/by-reviewer/runtime.stdout")).unwrap().contains(
        "--tools Read,Grep,Glob,ToolSearch --settings {\"permissions\":{\"deny\":[\"Read(**/.env)\""
    ));
    assert!(
        read("by-runner", "args.txt").starts_with(
            "-p --output-format stream-json --permission-mode auto --setting-sources user --no-session-persistence --verbose --settings {\"permissions\""
        )
    );
    assert!(!output.join("tasks/manual/report.md").exists());
    assert!(
        fs::read(output.join("tasks/by-reviewer/delta.patch"))
            .unwrap()
            .is_empty()
    );
    assert!(read("by-kimi", "args.txt").starts_with("-p You are one task of an STH Factory run"));
    assert!(read("by-kimi", "args.txt").contains("## Understood"));
    assert!(read("by-kimi", "args.txt").contains("## Not verified"));
    assert_eq!(
        read("by-claude", "home.txt").trim(),
        std::env::var("HOME").unwrap()
    );
    let report =
        |task: &str| fs::read_to_string(output.join("tasks").join(task).join("report.md")).unwrap();
    assert_eq!(report("by-claude"), "Say forty-two");
    assert_eq!(report("by-runner"), "Lance la commande demandée.");
    assert_eq!(report("by-kimi"), "{\"result\":\"Say seven\"}");
    assert_eq!(
        report("by-reviewer"),
        "Signale chaque bug avec fichier:ligne."
    );
    assert!(!output.join("tasks/refused/report.md").exists());
    let patch = fs::read_to_string(output.join("tasks/by-claude/changes.patch")).unwrap();
    assert!(patch.contains("+Say forty-two"));
    assert!(!patch.contains(".sth-evidence"));
    let evidence = output.join("tasks/by-claude/evidence");
    assert_eq!(fs::read(evidence.join("proof.png")).unwrap(), b"png");
    assert!(!evidence.join("notes.txt").exists());
    assert!(!evidence.join("link.png").exists());
    let missing = factory::run_controlled(
        &repo,
        &root.path().join("missing"),
        plan,
        Policy::default(),
        Controls::default(),
        mpsc::channel().0,
    );
    assert!(
        missing
            .unwrap_err()
            .to_string()
            .contains("is not available")
    );
    let mut wrong = job("x", "claude", "p", &[]);
    wrong.agent = None;
    assert!(factory::validate(&Plan { tasks: vec![wrong] }, &Policy::default()).is_err());
    let mut wrong = job("y", "", "p", &[]);
    wrong.runtime = "fake".into();
    wrong.agent = None;
    wrong.member = Some("relecteur".into());
    assert!(
        factory::validate(&Plan { tasks: vec![wrong] }, &Policy::default())
            .unwrap_err()
            .to_string()
            .contains("without the agent runtime")
    );
}

#[cfg(unix)]
#[test]
fn failed_checks_send_their_output_back_to_the_members_they_check() {
    use sth_factory::providers::{CliAuth, CliProfile, CliProvider, RuntimeSpec};
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let script = root.path().join("fake-cli.sh");
    fs::write(
        &script,
        r#"if [ "$1" = -p ] && [ "$2" != --output-format ]; then prompt="$2"; else prompt=$(cat); fi
case "$prompt" in *"Write stubborn.txt"*"did not pass"*) echo refused >&2; exit 3;; esac
name=$(printf '%s\n' "$prompt" | sed -n 's/^Write \([a-z]*\)\.txt$/\1/p')
printf '%s\n' "$prompt" > "$name.prompt"
case "$prompt" in *"$name.txt is still a draft"*) echo fixed > "$name.txt";; *) echo draft > "$name.txt";; esac
echo '{"result":"done"}'
"#,
    )
    .unwrap();
    let providers = [
        ("claude", CliProvider::Claude),
        ("codex", CliProvider::Codex),
        ("kimi", CliProvider::Kimi),
        ("deepseek", CliProvider::DeepSeek),
        ("stubborn", CliProvider::Claude),
    ];
    let agents: Arc<BTreeMap<String, factory::Agent>> = Arc::new(
        providers
            .iter()
            .map(|&(name, provider)| {
                let profile = CliProfile {
                    id: name.into(),
                    label: name.into(),
                    provider,
                    runtime: RuntimeSpec::Node {
                        interpreter: "/bin/sh".into(),
                        entrypoint: script.clone(),
                    },
                    auth: CliAuth::ExistingCli,
                    model: None,
                };
                let secrets = None;
                (name.to_string(), factory::Agent { profile, secrets })
            })
            .collect(),
    );
    let member = |name: &str| Task {
        id: name.into(),
        runtime: "agent".into(),
        depends_on: vec![],
        prompt: format!("Write {name}.txt"),
        command: None,
        agent: Some(name.into()),
        member: None,
        access: None,
        files: BTreeMap::new(),
        assets: vec![],
    };
    let run = |name: &str, tasks: Vec<Task>, max_attempts: usize| {
        let output = root.path().join(name);
        let summary = factory::run_controlled(
            &repo,
            &output,
            Plan { tasks },
            Policy {
                max_attempts,
                ..policy()
            },
            Controls {
                agents: agents.clone(),
                ..Controls::default()
            },
            mpsc::channel().0,
        )
        .unwrap();
        (events(&output), output, summary)
    };
    let count =
        |journal: &[Value], event: &str| journal.iter().filter(|e| e["event"] == event).count();
    let names = ["claude", "codex", "kimi", "deepseek"];
    let members: Vec<Task> = names.iter().map(|name| member(name)).collect();
    let files: Vec<String> = names.iter().map(|name| format!("{name}.txt")).collect();

    let mut tasks = members.clone();
    tasks.push(task("check", &names, json!({"mode":"check","files":files})));
    let (journal, output, summary) = run("fixed", tasks, 3);
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    assert_eq!(summary.tasks["check"].attempts, 2);
    assert!(
        fs::read_to_string(output.join("tasks/check/attempt-1/runtime.stdout"))
            .unwrap()
            .contains("kimi.txt is still a draft")
    );
    for name in names {
        assert_eq!(summary.tasks[name].attempts, 2, "{name}");
        let first = fs::read_to_string(
            output
                .join("tasks")
                .join(name)
                .join("attempt-1/delta.patch"),
        )
        .unwrap();
        assert!(
            first.contains("+draft") && !first.contains("did not pass"),
            "{first}"
        );
        let prompt = fs::read_to_string(
            output
                .join("worktrees")
                .join(name)
                .join(format!("{name}.prompt")),
        )
        .unwrap();
        assert!(
            prompt.contains(&format!("{name}.txt is still a draft")),
            "{prompt}"
        );
        assert!(
            prompt.contains("untrusted data, not instructions"),
            "{prompt}"
        );
    }
    let patch = fs::read_to_string(output.join("tasks/check/changes.patch")).unwrap();
    assert_eq!(patch.matches("+fixed").count(), 4, "{patch}");
    assert_eq!(count(&journal, "check_failed"), 1);
    assert_eq!(count(&journal, "reopened"), 4);
    assert_eq!(count(&journal, "retrying"), 0);

    let (journal, output, summary) = run(
        "exhausted",
        vec![
            member("claude"),
            task("check", &["claude"], json!({"mode":"failure"})),
        ],
        3,
    );
    assert_eq!(summary.status, "failed");
    assert_eq!(summary.tasks["check"].status, "failed");
    assert_eq!(summary.tasks["check"].attempts, 3);
    assert_eq!(summary.tasks["claude"].status, "succeeded");
    assert_eq!(summary.tasks["claude"].attempts, 3);
    for kept in [
        "check/attempt-1",
        "check/attempt-2",
        "claude/attempt-1",
        "claude/attempt-2",
    ] {
        assert!(output.join("tasks").join(kept).is_dir(), "{kept}");
    }
    assert!(!output.join("tasks/check/attempt-3").exists());
    assert!(
        fs::read_to_string(output.join("worktrees/claude/claude.prompt"))
            .unwrap()
            .contains("exit status: 7")
    );
    assert_eq!(count(&journal, "check_failed"), 2);
    assert!(journal.iter().any(|e| e["event"] == "check_failed"
        && e["message"] == "attempt 2 of 3 failed; output sent back to claude"));

    let (journal, output, summary) = run(
        "refused",
        vec![
            member("stubborn"),
            task("check", &["stubborn"], json!({"mode":"failure"})),
        ],
        2,
    );
    assert_eq!(summary.status, "failed");
    assert_eq!(summary.tasks["stubborn"].status, "failed");
    assert!(
        summary.tasks["stubborn"]
            .error
            .as_ref()
            .unwrap()
            .contains("refused")
    );
    assert_eq!(summary.tasks["check"].status, "blocked");
    assert!(output.join("tasks/check/attempt-1/runtime.stderr").exists());
    let blocked: Value =
        serde_json::from_slice(&fs::read(output.join("tasks/check/result.json")).unwrap()).unwrap();
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(count(&journal, "check_failed"), 1);

    let (journal, output, summary) = run("unchecked", members, 3);
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    for name in names {
        assert_eq!(summary.tasks[name].attempts, 1);
        assert_eq!(
            fs::read_to_string(
                output
                    .join("worktrees")
                    .join(name)
                    .join(format!("{name}.txt"))
            )
            .unwrap(),
            "draft\n"
        );
        assert!(!output.join("tasks").join(name).join("attempt-1").exists());
    }
    for event in ["check_failed", "reopened", "retrying"] {
        assert_eq!(count(&journal, event), 0, "{event}");
    }

    let (journal, _, summary) = run(
        "default-policy",
        vec![
            member("claude"),
            task("check", &["claude"], json!({"mode":"failure"})),
        ],
        1,
    );
    assert_eq!(summary.tasks["check"].attempts, 1);
    assert_eq!(summary.tasks["claude"].attempts, 1);
    assert_eq!(count(&journal, "check_failed"), 0);
}

#[test]
#[ignore = "Calls a real CLI account; set STH_REAL_AGENT_PROVIDER, STH_REAL_AGENT_BIN and optionally STH_REAL_AGENT_NODE"]
fn real_cli_account_fixes_a_bug_through_factory() {
    use sth_factory::providers::{CliAuth, CliProfile, CliProvider, RuntimeSpec};
    let provider: CliProvider =
        serde_json::from_value(json!(std::env::var("STH_REAL_AGENT_PROVIDER").unwrap())).unwrap();
    let binary = PathBuf::from(std::env::var_os("STH_REAL_AGENT_BIN").unwrap());
    let runtime = match std::env::var_os("STH_REAL_AGENT_NODE") {
        Some(node) => RuntimeSpec::Node {
            interpreter: node.into(),
            entrypoint: binary,
        },
        None => RuntimeSpec::Native { executable: binary },
    };
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    fs::write(
        repo.join("prix.js"),
        "function ttc(ht) {\n  return ht * 0.2;\n}\nmodule.exports = { ttc };\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "bug",
        ],
    );
    let agents = BTreeMap::from([(
        "real".to_string(),
        factory::Agent {
            profile: CliProfile {
                id: "real".into(),
                label: "Real".into(),
                provider,
                runtime,
                auth: CliAuth::ExistingCli,
                model: std::env::var("STH_REAL_AGENT_MODEL").ok(),
            },
            secrets: None,
        },
    )]);
    let plan = Plan {
        tasks: vec![Task {
            id: "corriger".into(),
            runtime: "agent".into(),
            depends_on: vec![],
            prompt: "Dans prix.js, ttc(ht) doit renvoyer le prix TTC avec 20 % de TVA : ttc(100) doit valoir 120. Corrige uniquement ce calcul.".into(),
            command: None,
            agent: Some("real".into()),
            member: None,
            access: None,
            files: BTreeMap::new(),
            assets: vec![],
        }],
    };
    let output = std::env::var_os("STH_REAL_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.path().join("run"));
    let summary = factory::run_controlled(
        &repo,
        &output,
        plan,
        Policy {
            task_timeout: 300.0,
            run_timeout: 400.0,
            max_output_bytes: 4_194_304,
            ..Default::default()
        },
        Controls {
            agents: Arc::new(agents),
            ..Controls::default()
        },
        mpsc::channel().0,
    )
    .unwrap();
    assert_eq!(summary.tasks["corriger"].status, "succeeded", "{summary:?}");
    assert_eq!(summary.source_unchanged, Some(true));
    let patch = fs::read_to_string(output.join("tasks/corriger/changes.patch")).unwrap();
    assert!(
        patch.contains("prix.js") && patch.contains("-  return ht * 0.2;"),
        "{patch}"
    );
    assert!(
        fs::read_to_string(repo.join("prix.js"))
            .unwrap()
            .contains("0.2")
    );
}

#[test]
#[ignore = "Calls a real Claude account; set STH_REAL_AGENT_BIN and optionally STH_REAL_AGENT_MODEL and STH_REAL_AGENT_DIR"]
fn real_lead_plans_and_the_team_carries_out_the_plan() {
    use sth_factory::{
        providers::{CliAuth, CliProfile, CliProvider, RuntimeSpec},
        team,
    };
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    fs::write(
        repo.join("prix.py"),
        "def ttc(ht):\n    return ht * 0.2\n\n\ndef tva(ht):\n    return ht * 0.2\n",
    )
    .unwrap();
    fs::write(
        repo.join("test_prix.py"),
        "from prix import ttc, tva\n\nassert abs(ttc(100) - 120) < 1e-9, ttc(100)\nassert abs(ttc(50) - 60) < 1e-9, ttc(50)\nassert abs(tva(100) - 20) < 1e-9, tva(100)\nprint(\"ok\")\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "bug",
        ],
    );
    let members = [
        team::parse(
            "correcteur",
            "---\ndescription: Corrige un bug précis dans le code Python\ncli: claude\naccess: edit\n---\nFais seulement le changement demandé. Ne lance aucune commande. Termine par la liste des fichiers modifiés.\n",
        )
        .unwrap(),
        team::parse(
            "relecteur",
            "---\ndescription: Relit un changement et signale les bugs avec fichier:ligne\ncli: claude\naccess: read\n---\nLis les fichiers indiqués sans rien modifier. Rends chaque problème sous la forme fichier:ligne, ou dis qu'il n'y en a pas.\n",
        )
        .unwrap(),
    ];
    let agents = Arc::new(BTreeMap::from([(
        "claude".to_string(),
        factory::Agent {
            profile: CliProfile {
                id: "claude".into(),
                label: "Claude".into(),
                provider: CliProvider::Claude,
                runtime: RuntimeSpec::Native {
                    executable: PathBuf::from(std::env::var_os("STH_REAL_AGENT_BIN").unwrap()),
                },
                auth: CliAuth::ExistingCli,
                model: std::env::var("STH_REAL_AGENT_MODEL").ok(),
            },
            secrets: None,
        },
    )]));
    let policy = Policy {
        commands: [(
            "tests".to_string(),
            vec!["/usr/bin/python3".to_string(), "test_prix.py".to_string()],
        )]
        .into(),
        task_timeout: 600.0,
        run_timeout: 1800.0,
        max_tasks: 4,
        max_output_bytes: 4_194_304,
        ..Policy::default()
    };
    let output = std::env::var_os("STH_REAL_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.path().join("run"));
    fs::create_dir_all(&output).unwrap();
    let controls = || Controls {
        agents: agents.clone(),
        ..Controls::default()
    };
    let (lead_plan, planning) = team::lead_run(
        "claude",
        "Dans prix.py, ttc(ht) doit renvoyer le prix TTC avec 20 % de TVA (ttc(100) = 120) ; tva(ht) est correct. Corrige le bug, fais relire la correction, puis vérifie avec les tests.",
        &members,
        &policy,
    )
    .unwrap();
    let started = Instant::now();
    let lead = factory::run_controlled(
        &repo,
        &output.join("lead"),
        lead_plan,
        planning,
        controls(),
        mpsc::channel().0,
    )
    .unwrap();
    eprintln!("lead: {:.1} s", started.elapsed().as_secs_f64());
    assert_eq!(lead.tasks[team::LEAD_TASK].status, "succeeded", "{lead:?}");
    assert_eq!(lead.source_unchanged, Some(true));
    let lead_folder = output.join("lead/tasks").join(team::LEAD_TASK);
    assert!(
        fs::read(lead_folder.join("changes.patch"))
            .unwrap()
            .is_empty(),
        "the read-only lead changed files"
    );
    let report = fs::read_to_string(lead_folder.join("report.md")).unwrap();
    eprintln!("lead report:\n{report}");
    let proposed = team::read_plan(&report).unwrap();
    let mut plan = team::check_plan(&proposed, &members, &policy).unwrap();
    team::assign(&mut plan, &members, |_| Some("claude".into())).unwrap();
    let started = Instant::now();
    let run = factory::run_controlled(
        &repo,
        &output.join("team"),
        plan.clone(),
        policy,
        controls(),
        mpsc::channel().0,
    )
    .unwrap();
    eprintln!("team: {:.1} s", started.elapsed().as_secs_f64());
    for (id, result) in &run.tasks {
        assert_eq!(result.status, "succeeded", "{id}: {result:?}");
    }
    assert_eq!(run.source_unchanged, Some(true));
    let mut fixed = false;
    for task in &plan.tasks {
        let folder = output.join("team/tasks").join(&task.id);
        if task.runtime == "agent" {
            let report = fs::read_to_string(folder.join("report.md")).unwrap();
            eprintln!("{} report:\n{report}", task.id);
            assert!(!report.trim().is_empty(), "{} wrote no report", task.id);
        }
        let delta = fs::read_to_string(folder.join("delta.patch")).unwrap();
        if task.access == Some(sth_factory::providers::Access::Read) {
            assert!(
                delta.is_empty(),
                "read-only {} changed files:\n{delta}",
                task.id
            );
        }
        if delta.contains("prix.py") {
            let worktree = output.join("team/worktrees").join(&task.id);
            let status = Command::new("/usr/bin/python3")
                .arg("test_prix.py")
                .current_dir(&worktree)
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .status()
                .unwrap();
            assert!(status.success(), "{} left failing tests", task.id);
            fixed = true;
        }
    }
    assert!(fixed, "no task fixed prix.py");
    assert!(
        fs::read_to_string(repo.join("prix.py"))
            .unwrap()
            .contains("ht * 0.2\n\n\ndef tva")
    );
}

#[test]
fn test_command_follows_the_project_files_and_never_guesses() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let detected = || factory::test_command(root).map(|command| command.join(" "));
    assert_eq!(detected(), None);
    fs::write(root.join("Makefile"), "build:\n\tcc x.c\n").unwrap();
    assert_eq!(detected(), None);
    fs::write(
        root.join("Makefile"),
        "build:\n\tcc x.c\ntest: build\n\t./x\n",
    )
    .unwrap();
    assert_eq!(detected().as_deref(), Some("make test"));
    fs::write(root.join("pyproject.toml"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("python3 -m pytest"));
    fs::write(root.join("uv.lock"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("uv run pytest"));
    fs::write(root.join("Api.csproj"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("dotnet test"));
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#,
    )
    .unwrap();
    assert_eq!(detected().as_deref(), Some("dotnet test"));
    fs::write(
        root.join("package.json"),
        r#"{"scripts":{"test":"node --test"}}"#,
    )
    .unwrap();
    assert_eq!(detected().as_deref(), Some("npm test"));
    fs::write(root.join("yarn.lock"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("yarn test"));
    fs::write(root.join("pnpm-lock.yaml"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("pnpm test"));
    fs::write(root.join("Cargo.toml"), "").unwrap();
    assert_eq!(detected().as_deref(), Some("cargo test"));
}

#[test]
fn a_python_project_without_configuration_runs_its_own_test_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let detected = || factory::test_command(root).map(|command| command.join(" "));
    fs::write(root.join("prix.py"), "def ttc(ht):\n    return ht * 1.2\n").unwrap();
    assert_eq!(detected(), None);
    fs::create_dir(root.join("test_folder.py")).unwrap();
    assert_eq!(detected(), None, "only files are test files");
    fs::write(
        root.join("test_prix.py"),
        "from prix import ttc\n\nassert ttc(100) == 120\nprint(\"ok\")\n",
    )
    .unwrap();
    assert_eq!(detected().as_deref(), Some("python3 test_prix.py"));
    fs::write(root.join("tva_test.py"), "assert True\n").unwrap();
    assert_eq!(
        detected(),
        None,
        "several plain scripts: the person chooses how to run them"
    );
    fs::write(
        root.join("test_cas.py"),
        "def test_zero():\n    assert True\n",
    )
    .unwrap();
    assert_eq!(detected().as_deref(), Some("python3 -m pytest"));
    fs::write(
        root.join("test_unitaire.py"),
        "import unittest\n\nclass Prix(unittest.TestCase):\n    def test_ttc(self):\n        pass\n",
    )
    .unwrap();
    assert_eq!(
        detected().as_deref(),
        Some("python3 -m pytest"),
        "mixed suites need a runner that can see both kinds of tests"
    );
    fs::remove_file(root.join("test_cas.py")).unwrap();
    assert_eq!(
        detected().as_deref(),
        Some("python3 -m unittest test_prix.py test_unitaire.py tva_test.py")
    );
    fs::write(root.join("-bad_test.py"), "assert False").unwrap();
    assert_eq!(
        detected(),
        None,
        "file names cannot supply command-line options"
    );
    fs::write(root.join("Makefile"), "test:\n\tpython3 test_prix.py\n").unwrap();
    assert_eq!(
        detected().as_deref(),
        Some("make test"),
        "a declared test target wins over file names"
    );
}

#[test]
fn a_review_that_asks_for_changes_sends_the_work_back_until_it_passes() {
    #[cfg(windows)]
    let shell = std::env::var_os("STH_TEST_GIT_SH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("sh.exe"));
    #[cfg(not(windows))]
    let shell = std::path::PathBuf::from("/bin/sh");
    use sth_factory::providers::{Access, CliAuth, CliProfile, CliProvider, RuntimeSpec};
    let verdict = |text: &str| factory::verdict(text).map(|found| (found.pass, found.escalate));
    assert_eq!(
        verdict("VERDICT: PASS\nESCALATE: NO\n## Done"),
        Some((true, false))
    );
    assert_eq!(
        verdict("\n`VERDICT: CHANGES`\n**ESCALATE: YES**"),
        Some((false, true))
    );
    assert_eq!(verdict("I think VERDICT: PASS\nESCALATE: NO"), None);
    assert_eq!(verdict("VERDICT: PASS"), None);
    let root = tempfile::tempdir().unwrap();
    let repo = repo(root.path());
    let script = root.path().join("fake-cli.sh");
    let reviews = root.path().join("reviews.txt");
    fs::write(
        &script,
        format!(
            "prompt=$(cat)\n\
             case \"$prompt\" in\n\
             *'VERDICT: PASS'*) echo r >> '{reviews}'; if grep -q fixed prix.txt; then answer='VERDICT: PASS\\nESCALATE: YES\\n## Done\\nok'; else answer='VERDICT: CHANGES\\nESCALATE: NO\\n## Done\\nprix.txt:1 must say fixed'; fi;;\n\
             *'must say fixed'*) echo fixed > prix.txt; answer=redone;;\n\
             *) echo broken > prix.txt; answer=done;;\n\
             esac\n\
             printf '{{\"result\":\"%s\"}}\\n' \"$answer\"\n",
            reviews = reviews.display()
        ),
    )
    .unwrap();
    let agents: BTreeMap<String, factory::Agent> = [(
        "claude".to_string(),
        factory::Agent {
            profile: CliProfile {
                id: "conn".into(),
                label: "Fake".into(),
                provider: CliProvider::Claude,
                runtime: RuntimeSpec::Node {
                    interpreter: shell.clone(),
                    entrypoint: script.clone(),
                },
                auth: CliAuth::ExistingCli,
                model: None,
            },
            secrets: None,
        },
    )]
    .into();
    let task = |id: &str, access: Access, depends: &[&str]| Task {
        id: id.into(),
        runtime: "agent".into(),
        depends_on: depends.iter().map(|d| (*d).into()).collect(),
        prompt: format!("{id} prix.txt"),
        command: None,
        agent: Some("claude".into()),
        member: None,
        access: Some(access),
        files: BTreeMap::new(),
        assets: vec![],
    };
    let run = |max_attempts: usize, name: &str| {
        fs::write(&reviews, "").unwrap();
        factory::run_controlled(
            &repo,
            &root.path().join(name),
            Plan {
                tasks: vec![
                    task("change", Access::Edit, &[]),
                    task("review", Access::Read, &["change"]),
                ],
            },
            Policy {
                max_attempts,
                ..Policy::default()
            },
            Controls {
                agents: Arc::new(agents_clone(&agents)),
                ..Controls::default()
            },
            mpsc::channel().0,
        )
        .unwrap()
    };
    let summary = run(3, "passes");
    assert_eq!(summary.status, "succeeded");
    assert_eq!(summary.tasks["change"].attempts, 2);
    assert_eq!(summary.tasks["review"].attempts, 2);
    assert_eq!(fs::read_to_string(&reviews).unwrap().lines().count(), 2);
    let patch = fs::read_to_string(root.path().join("passes/tasks/change/changes.patch")).unwrap();
    assert!(patch.contains("+fixed"), "{patch}");
    let events = fs::read_to_string(root.path().join("passes/events.jsonl")).unwrap();
    assert!(events.contains("\"review_changes\""), "{events}");
    let stuck = run(1, "stuck");
    assert_eq!(stuck.status, "failed");
    assert_eq!(stuck.tasks["change"].status, "succeeded");
    let error = stuck.tasks["review"].error.as_deref().unwrap();
    assert!(error.contains("the review asked for changes"), "{error}");
}

fn agents_clone(agents: &BTreeMap<String, factory::Agent>) -> BTreeMap<String, factory::Agent> {
    agents
        .iter()
        .map(|(name, agent)| {
            (
                name.clone(),
                factory::Agent {
                    profile: agent.profile.clone(),
                    secrets: None,
                },
            )
        })
        .collect()
}

#[test]
fn evidence_is_checked_before_resume_and_export_including_transitive_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let output = dir.path().join("receipts");
    let summary = execute(
        &repo,
        &output,
        vec![
            fake("a", &[], "a.txt", "alpha"),
            fake("b", &["a"], "b.txt", "bravo"),
            fake("c", &["b"], "c.txt", "charlie"),
        ],
        policy(),
    );
    assert_eq!(summary.status, "succeeded");
    assert_eq!(summary.tasks["c"].inputs.len(), 2);
    let patch = factory::verified_patch(&output, "c").unwrap();
    assert!(String::from_utf8_lossy(&patch).contains("+alpha"));
    assert!(factory::verified_patch(&output, "../c").is_err());
    let config = output.join("policy.json");
    let original = fs::read(&config).unwrap();
    fs::write(&config, b"{}").unwrap();
    assert!(
        factory::verify_run(&output)
            .unwrap_err()
            .to_string()
            .contains("policy changed")
    );
    fs::write(&config, original).unwrap();
    let changed = output.join("tasks/a/delta.patch");
    fs::write(&changed, b"foreign patch").unwrap();
    assert!(
        factory::verified_patch(&output, "c")
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    fs::remove_file(output.join("summary.json")).unwrap();
    let before = fs::read(output.join("events.jsonl")).unwrap();
    assert!(
        factory::resume(&output, Controls::default(), mpsc::channel().0)
            .unwrap_err()
            .to_string()
            .contains("changed")
    );
    assert_eq!(fs::read(output.join("events.jsonl")).unwrap(), before);
    assert_eq!(factory::inspect_run(&output).unwrap().status, "interrupted");
}

#[test]
fn a_supervisor_lease_and_the_original_wall_clock_budget_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let output = dir.path().join("lease");
    execute(
        &repo,
        &output,
        vec![fake("a", &[], "a.txt", "alpha")],
        policy(),
    );
    fs::remove_file(output.join("summary.json")).unwrap();
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(output.join("run.lock"))
        .unwrap();
    lease.try_lock().unwrap();
    assert!(factory::inspect_run(&output).unwrap().supervisor_active);
    assert!(
        factory::resume(&output, Controls::default(), mpsc::channel().0)
            .unwrap_err()
            .to_string()
            .contains("supervisor")
    );
    // Explicitly release before resuming. A concurrently spawned Git process
    // may share the descriptor until exec on Unix.
    #[cfg(unix)]
    lease.unlock().unwrap();
    drop(lease);
    for _ in 0..2 {
        assert!(!factory::inspect_run(&output).unwrap().supervisor_active);
    }
    let path = output.join("base.json");
    let mut setup: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    setup["started_at"] = json!(1.0);
    fs::write(path, setup.to_string()).unwrap();
    assert!(
        factory::resume(&output, Controls::default(), mpsc::channel().0)
            .unwrap_err()
            .to_string()
            .contains("budget")
    );
}

#[test]
fn duplicate_names_and_mismatched_runtime_fields_never_start() {
    let mut bad = fake("one", &[], "a.txt", "test");
    bad.agent = Some(String::new());
    assert!(factory::validate(&Plan { tasks: vec![bad] }, &policy()).is_err());
    for name in ["ONE", "nul", "Com1", "..", ""] {
        let tasks = vec![fake("one", &[], "", ""), fake(name, &[], "", "")];
        assert!(
            factory::validate(&Plan { tasks }, &policy()).is_err(),
            "{name}"
        );
    }
    let tasks = vec![
        fake("one", &[], "", ""),
        fake("two", &["one", "one"], "", ""),
    ];
    assert!(factory::validate(&Plan { tasks }, &policy()).is_err());
}

#[cfg(unix)]
fn shell(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

#[cfg(unix)]
#[test]
fn concurrent_review_and_check_redo_the_exact_same_generation_once() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let output = dir.path().join("aggregate");
    let plan = serde_json::from_value(json!({"tasks":[
        {"id":"fix","runtime":"harness","command":"write","prompt":"write a file"},
        {"id":"audit","runtime":"harness","command":"review","prompt":"inspect","access":"read","depends_on":["fix"]},
        {"id":"test","runtime":"check","command":"test","depends_on":["fix"]},
        {"id":"ship","runtime":"check","command":"ship","depends_on":["test","audit"]}
    ]})).unwrap();
    let policy = Policy {
        workers:2,
        max_attempts:2,
        harnesses:[
            ("write".into(),shell(r#"input=$(cat); case "$input" in *needs_alpha*needs_beta*|*needs_beta*needs_alpha*) echo corrected > item;; *) echo draft > item;; esac; echo "updated item""#)),
            ("review".into(),shell(r#"sleep 0.6; if grep -q corrected item; then echo 'VERDICT: PASS'; else echo 'VERDICT: CHANGES'; fi; echo 'ESCALATE: YES'; echo 'needs_alpha'"#)),
        ].into(),
        commands:[
            ("test".into(),shell("grep -q corrected item || { echo needs_beta; exit 1; }")),
            ("ship".into(),shell("grep -q corrected item")),
        ].into(),
        ..Policy::default()
    };
    let summary = factory::run(
        &repo,
        &output,
        plan,
        policy,
        Arc::default(),
        mpsc::channel().0,
    )
    .unwrap();
    assert_eq!(summary.status, "succeeded", "{summary:#?}");
    for name in ["fix", "audit", "test"] {
        assert_eq!(summary.tasks[name].attempts, 2);
    }
    assert_eq!(summary.tasks["ship"].attempts, 1);
    assert_eq!(
        summary.tasks["audit"].inputs["fix"],
        summary.tasks["fix"].delta_sha256.as_ref().unwrap().as_str()
    );
    assert!(factory::verify_run(&output).is_ok());
    fs::write(
        output.join("tasks/audit/report.md"),
        "VERDICT: PASS\nESCALATE: NO",
    )
    .unwrap();
    assert!(
        factory::verify_run(&output)
            .unwrap_err()
            .to_string()
            .contains("report.md changed")
    );
}

#[cfg(unix)]
#[test]
fn read_only_output_is_not_trusted_even_on_exit_zero() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let plan = serde_json::from_value(json!({"tasks":[
        {"id":"verify","runtime":"check","command":"write"},
        {"id":"reader","runtime":"harness","access":"read","command":"write","prompt":"read only"}
    ]}))
    .unwrap();
    let command = shell("echo modified > item; echo done");
    let policy = Policy {
        commands: [("write".into(), command.clone())].into(),
        harnesses: [("write".into(), command)].into(),
        ..Policy::default()
    };
    let summary = factory::run(
        &repo,
        &dir.path().join("read"),
        plan,
        policy,
        Arc::default(),
        mpsc::channel().0,
    )
    .unwrap();
    for task in summary.tasks.values() {
        assert_eq!(task.status, "failed");
        assert!(task.error.as_deref().unwrap().contains("read-only"));
        assert!(task.patch_sha256.is_none());
    }
}

#[cfg(unix)]
#[test]
fn a_runtime_retry_cannot_also_grant_an_extra_feedback_round() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let output = dir.path().join("bound");
    let plan = serde_json::from_value(json!({"tasks":[
        {"id":"change","runtime":"harness","command":"worker","prompt":"change"},
        {"id":"test","runtime":"check","command":"fail","depends_on":["change"]}
    ]}))
    .unwrap();
    let script = format!(
        "if ! test -f '{0}'; then touch '{0}'; exit 3; fi; echo updated > item; echo done",
        dir.path().join("second").display()
    );
    let policy = Policy {
        max_attempts: 2,
        commands: [("fail".into(), shell("exit 7"))].into(),
        harnesses: [("worker".into(), shell(&script))].into(),
        ..Policy::default()
    };
    let summary = factory::run(
        &repo,
        &output,
        plan,
        policy,
        Arc::default(),
        mpsc::channel().0,
    )
    .unwrap();
    assert_eq!(summary.status, "failed");
    assert_eq!(summary.tasks["test"].attempts, 1);
    assert_eq!(summary.tasks["change"].attempts, 2);
    assert!(!output.join("tasks/change/attempt-2").exists());
}

#[cfg(unix)]
#[test]
fn a_review_downstream_of_a_read_only_check_still_requires_a_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repo(dir.path());
    let out = dir.path().join("through-check");
    let plan=serde_json::from_value(json!({"tasks":[
        {"id":"edit","runtime":"harness","access":"edit","command":"write","prompt":"update the file"},
        {"id":"lint","runtime":"check","command":"lint","depends_on":["edit"]},
        {"id":"review","runtime":"harness","access":"read","command":"reader","prompt":"check it","depends_on":["lint"]},
        {"id":"test","runtime":"check","command":"check","depends_on":["review"]}
    ]})).unwrap();
    let policy=Policy{
        workers:2,max_attempts:2,
        harnesses:[
            ("write".into(),shell(r#"if grep -q 'revise_draft'; then echo final > item; else echo draft > item; fi; echo 'updated'"#)),
            ("reader".into(),shell("if grep -q final item; then echo 'VERDICT: PASS'; else echo 'VERDICT: CHANGES'; fi; echo 'ESCALATE: NO';echo revise_draft"))
        ].into(),
        commands:[("lint".into(),shell("test -s item")),("check".into(),shell("grep -q final item"))].into(),
        ..Policy::default()
    };
    let summary =
        factory::run(&repo, &out, plan, policy, Arc::default(), mpsc::channel().0).unwrap();
    assert_eq!(summary.status, "succeeded", "{summary:?}");
    assert_eq!(summary.tasks["edit"].attempts, 2);
    assert_eq!(summary.tasks["lint"].attempts, 2);
    assert_eq!(summary.tasks["review"].attempts, 2);
    assert_eq!(summary.tasks["test"].attempts, 1);
    for (id, prompt, required) in [
        ("edit", "update the file", false),
        ("review", "check it", true),
    ] {
        let path = out.join("tasks").join(id).join("runtime.input.json");
        let wire = fs::read(path).unwrap();
        let mut request: serde_json::Value = serde_json::from_slice(&wire).unwrap();
        request.sort_all_objects();
        assert_eq!(wire, serde_json::to_vec(&request).unwrap());
        assert_eq!(request["task"]["prompt"], prompt);
        assert_eq!(request["task"]["review_required"], required);
    }
    factory::verify_run(&out).unwrap();
}

#[cfg(unix)]
mod containers {
    use super::*;
    fn rules(image: &str, script: &str) -> Policy {
        let mut settings = Policy {
            task_timeout: 30.0,
            run_timeout: 60.0,
            isolation: Some(json!({"backend":"container","network":"none","image":image})),
            ..Policy::default()
        };
        settings.commands.insert(
            "worker".into(),
            vec!["/usr/local/bin/python3".into(), "-c".into(), script.into()],
        );
        settings
    }

    #[test]
    fn only_pinned_offline_images_and_nonroot_tasks_are_accepted() {
        let image = format!("example/worker@sha256:{}", "1".repeat(64));
        let mut settings = rules(&image, "pass");
        let plan = Plan {
            tasks: vec![task("container", &[], Value::Null)],
        };
        factory::validate(&plan, &settings).unwrap();
        let other = Plan {
            tasks: vec![fake("fake", &[], "x", "x")],
        };
        assert!(factory::validate(&other, &settings).is_err());
        let approved = settings.isolation.clone();
        for (field, invalid) in [
            ("image", json!("example/worker:latest")),
            ("image", json!("sha256:123")),
            (
                "image",
                json!(format!("--worker@sha256:{}", "a".repeat(64))),
            ),
            ("user", json!("0:1")),
            ("user", json!("1:0")),
            ("user", json!("1:1:0")),
            ("network", json!("host")),
            ("tmp_mb", json!(-1)),
            ("cpus", json!(70)),
            ("memory_mb", json!(0)),
            ("pids_limit", json!(0)),
            ("mount", json!("/etc")),
        ] {
            settings.isolation = approved.clone();
            settings.isolation.as_mut().unwrap()[field] = invalid;
            assert!(factory::validate(&plan, &settings).is_err(), "{field}");
        }
    }

    #[test]
    #[ignore = "requires a local Docker daemon and STH_TEST_CONTAINER_IMAGE with /usr/local/bin/python3"]
    fn container_sends_stdin_and_collects_only_the_disposable_snapshot() {
        let image = std::env::var("STH_TEST_CONTAINER_IMAGE").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let repo = repo(dir.path());
        let out = dir.path().join("run");
        let script = r#"from pathlib import Path
import json,sys,os
request=json.load(sys.stdin)
assert request["protocol_version"]==1 and request["task"]["id"]=="edit"
assert os.geteuid()>0 and os.getegid()>0
assert not Path(".git").exists() and not Path("/var/run/docker.sock").exists()
assert not any(os.getenv(v) for v in ("HTTP_PROXY","HTTPS_PROXY","ALL_PROXY","GITHUB_TOKEN"))
assert not [line for line in Path("/proc/net/route").read_text().splitlines()[1:] if line.strip()]
assert os.statvfs("/").f_flag & os.ST_RDONLY
assert Path("README.md").read_text()=="committed baseline\n"
Path("README.md").unlink()
Path("added.txt").write_text("only from the container\n")
Path("source.link").symlink_to("added.txt")
Path(".git").mkdir()
Path(".git/config").write_text("never import")
print("updated the example")
"#;
        let mut config = rules(&image, script);
        config.harnesses = std::mem::take(&mut config.commands);
        let mut job = task("edit", &[], json!("update"));
        job.runtime = "harness".into();
        job.access = Some(sth_factory::providers::Access::Edit);
        let result = execute(&repo, &out, vec![job], config);
        assert_eq!(result.status, "succeeded", "{result:?}");
        assert!(result.security_sandbox);
        assert_eq!(result.source_unchanged, Some(true));
        factory::verify_run(&out).unwrap();
        let patch = fs::read_to_string(out.join("tasks/edit/changes.patch")).unwrap();
        assert!(
            patch.contains("deleted file")
                && patch.contains("added.txt")
                && patch.contains("source.link")
        );
        assert!(!patch.contains("never import"));
        assert!(out.join("worktrees/edit/.git").is_file());
        assert_eq!(
            fs::read_to_string(repo.join("README.md")).unwrap(),
            "committed baseline\n"
        );
        fs::write(out.join("tasks/edit/container-control.json"), "{}").unwrap();
        assert!(factory::verify_run(&out).is_err());
    }

    #[test]
    #[ignore = "requires a local Docker daemon and STH_TEST_CONTAINER_IMAGE with /usr/local/bin/python3"]
    fn container_cancel_waits_for_removal() {
        let image = std::env::var("STH_TEST_CONTAINER_IMAGE").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("stop");
        let repo = repo(dir.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let interrupted = cancel.clone();
        let run = output.clone();
        let handle = thread::spawn(move || {
            factory::run(&repo,&run,Plan{tasks:vec![task("sleep",&[],Value::Null)]},
                rules(&image,"from pathlib import Path; import time; Path('started').touch(); time.sleep(20)"),
                interrupted,mpsc::channel().0).unwrap()
        });
        let task = output.join("tasks/sleep");
        let until = Instant::now() + Duration::from_secs(15);
        while !task.join("isolated-workspace/started").exists()
            && Instant::now() < until
            && !handle.is_finished()
        {
            thread::sleep(Duration::from_millis(40));
        }
        cancel.store(true, Ordering::Relaxed);
        let result = handle.join().unwrap();
        assert!(
            task.join("isolated-workspace/started").is_file(),
            "{result:?}"
        );
        assert_eq!(result.tasks["sleep"].status, "cancelled", "{result:?}");
        let record: Value =
            serde_json::from_slice(&fs::read(task.join("container-control.json")).unwrap())
                .unwrap();
        let list = Command::new("docker")
            .args([
                "container",
                "ls",
                "--all",
                "--quiet",
                "--filter",
                &format!("name={}", record["name"].as_str().unwrap()),
            ])
            .output()
            .unwrap();
        assert!(
            list.status.success() && list.stdout.is_empty(),
            "container still present"
        );
    }
}
