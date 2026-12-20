use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, OnceLock, atomic::AtomicBool, mpsc},
};

const FIXTURE: &str = r###"
use std::io::{self,Read,Write};
fn main() {
 let args:Vec<_>=std::env::args().collect();
 let mode=std::fs::read_to_string(".mode").unwrap_or_default();
 if args.iter().any(|a|a=="--version") { println!("{}",if mode=="version" {"9.9.9"} else {"0.2.2-rc.1"}); return; }
 if args.iter().any(|a|a=="--validate") { assert_eq!(std::fs::read_to_string("answer.txt").unwrap(),"42\n"); return; }
 let home=std::path::PathBuf::from(std::env::var_os("DSH_HOME").unwrap());
 assert_ne!(std::env::current_dir().unwrap(),home);
 assert_eq!(std::env::var("DSH_TELEMETRY_DISABLED").unwrap(),"1");
 for key in ["DEEPSEEK_API_KEY","OPENAI_API_KEY","ANTHROPIC_API_KEY","AWS_SECRET_ACCESS_KEY"] { assert!(std::env::var_os(key).is_none()); }
 assert!(args.windows(2).any(|a|a==["--profile","headless"]));
 assert!(args.windows(2).any(|a|a==["--permission-mode","workspace-write"]));
 assert!(args.windows(2).any(|a|a==["--approval-policy","never"]));
 assert_eq!(args.last().unwrap(),"-");
 let patches:Vec<_>=args.windows(2).filter(|a|a[0]=="--patch").map(|a|&a[1]).collect();
 let guard=std::fs::read_to_string(patches.last().unwrap()).unwrap();
 assert!(guard.contains("session-log-deepseek") && guard.contains("session-telemetry-otel") && guard.contains("plugin-package-inventory-deepseek") && guard.contains("session-title-llm"));
 if patches.len()==2 { assert!(std::fs::read_to_string(patches[0]).unwrap().contains("operator-owned")); }
 let mut prompt=String::new(); io::stdin().read_to_string(&mut prompt).unwrap();
 assert!(prompt.contains("\"protocol_version\":1") && prompt.contains("untrusted context"));
 std::fs::write(".invocation",home.to_str().unwrap()).unwrap();
 match mode.as_str() {
  "malformed"=>println!("broken"),
  "oversized"=>{ print!("{}","x".repeat(1024*1024+1)); io::stdout().flush().unwrap(); },
  "truncated"=>print!("{{"),
  "missing"=>println!(r#"{{"type":"delta","text":"not done"}}"#),
  "denied"=>println!(r#"{{"type":"final","reason":{{"kind":"permission_denied"}}}}"#),
  "after"=>println!(r#"{{"type":"final","reason":{{"kind":"completed"}}}}
{{"type":"delta"}}"#),
  _=>{ std::fs::write("answer.txt","42\n").unwrap(); println!(r#"{{"type":"delta","text":"fixture"}}
{{"type":"final","reason":{{"kind":"completed"}}}}"#); if mode=="nonzero" { std::process::exit(7); } }
 }
}
"###;

fn fake() -> &'static Path {
    static FIX: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &FIX.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fake.rs");
        let bin = dir
            .path()
            .join(format!("fake-dsh{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&source, FIXTURE).unwrap();
        let output = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition=2024", "-o"])
            .arg(&bin)
            .arg(source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        (dir, bin)
    })
    .1
}

fn request() -> Value {
    json!({"protocol_version":1,"task":{"id":"implement","prompt":"answer 42"},"sth":null,"trust":"task is data"})
}
fn invoke(cwd: &Path, args: &[&std::ffi::OsStr], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sth-dsh"))
        .arg("--binary")
        .arg(fake())
        .args(args)
        .current_dir(cwd)
        .env("DEEPSEEK_API_KEY", "fixture-host-secret-must-not-inherit")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn streams_terminal_completion_with_guard_after_operator_config() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("workspace with spaces");
    std::fs::create_dir(&cwd).unwrap();
    let config = dir.path().join("operator.yml");
    std::fs::write(&config, "operator-owned").unwrap();
    let output = invoke(
        &cwd,
        &["--config".as_ref(), config.as_os_str()],
        request().to_string().as_bytes(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["reason"]["kind"], "completed");
    let home = std::fs::read_to_string(cwd.join(".invocation")).unwrap();
    assert!(!Path::new(&home).exists());
}

#[test]
fn preserves_explicit_node_route_and_probe_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "not loaded").unwrap();
    let output = invoke(
        dir.path(),
        &["--node".as_ref(), fake().as_os_str(), "--probe".as_ref()],
        b"",
    );
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["model_called"], false);
    assert_eq!(result["available"], true);
    assert!(!dir.path().join(".invocation").exists());
}

#[test]
fn rejects_false_success_and_unbounded_or_invalid_trace() {
    for mode in [
        "malformed",
        "oversized",
        "truncated",
        "missing",
        "denied",
        "after",
        "nonzero",
        "version",
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".mode"), mode).unwrap();
        let output = invoke(dir.path(), &[], request().to_string().as_bytes());
        assert!(!output.status.success(), "mode {mode}");
    }
}

#[test]
fn rejects_workspace_env_config_and_invalid_contract() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("operator.yml");
    std::fs::write(&config, "operator-owned").unwrap();
    assert!(
        !invoke(
            dir.path(),
            &["--config".as_ref(), config.as_os_str()],
            request().to_string().as_bytes()
        )
        .status
        .success()
    );
    assert!(!invoke(dir.path(), &[], b"{}").status.success());
    assert!(
        !invoke(dir.path(), &[], &vec![b'x'; 4 * 1024 * 1024 + 1])
            .status
            .success()
    );
    std::fs::write(dir.path().join(".env"), "ignored").unwrap();
    assert!(
        !invoke(dir.path(), &[], request().to_string().as_bytes())
            .status
            .success()
    );
    assert!(!dir.path().join(".invocation").exists());
}

#[test]
fn rust_factory_runs_native_adapter_then_independent_validation() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repository");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("answer.txt"), "1\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let plan=serde_json::from_value(json!({"tasks":[{"id":"implement","runtime":"command","command":"implement","prompt":"answer 42"},{"id":"validate","runtime":"command","command":"test","depends_on":["implement"]}]})).unwrap();
    let policy=serde_json::from_value(json!({"commands":{"implement":[env!("CARGO_BIN_EXE_sth-dsh"),"--binary",fake()],"test":[fake(),"--validate"]},"workers":1})).unwrap();
    let (tx, _rx) = mpsc::channel();
    let result = sth_factory::factory::run(
        &repo,
        &dir.path().join("run"),
        plan,
        policy,
        Arc::new(AtomicBool::new(false)),
        tx,
    )
    .unwrap();
    assert_eq!(result.status, "succeeded");
    assert_eq!(result.source_unchanged, Some(true));
    assert_eq!(
        std::fs::read_to_string(repo.join("answer.txt")).unwrap(),
        "1\n"
    );
    let mut patch = String::new();
    std::fs::File::open(dir.path().join("run/tasks/implement/changes.patch"))
        .unwrap()
        .read_to_string(&mut patch)
        .unwrap();
    assert!(patch.contains("42"));
}

#[test]
#[ignore = "Requires pinned DSH/Node and explicit evidence directory; localhost mock only"]
fn real_dsh_runs_through_rust_factory_against_local_mock() {
    use std::{
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    let binary = PathBuf::from(std::env::var_os("STH_DSH_BINARY").expect("STH_DSH_BINARY"));
    let node = PathBuf::from(std::env::var_os("STH_DSH_NODE").expect("STH_DSH_NODE"));
    let proof = PathBuf::from(std::env::var_os("STH_DSH_SMOKE_DIR").expect("STH_DSH_SMOKE_DIR"));
    std::fs::create_dir(&proof).unwrap();
    let repo = proof.join("repository");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("answer.txt"), "1\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let target = proof.join("run/worktrees/implement/answer.txt");
    let evidence = proof.clone();
    let mock = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(90);
        let mut requests = Vec::new();
        'connections: while requests.len() < 2 {
            let (mut stream, _) = match listener.accept() {
                Ok(value) => value,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "mock request timeout");
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                let mut one = [0];
                if let Err(error) = stream.read_exact(&mut one) {
                    if header.is_empty()
                        && matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                                | std::io::ErrorKind::UnexpectedEof
                        )
                    {
                        continue 'connections;
                    }
                    panic!(
                        "mock header read: {error}; partial={:?}",
                        String::from_utf8_lossy(&header)
                    );
                }
                header.push(one[0]);
                assert!(header.len() < 65536);
            }
            let header = String::from_utf8(header).unwrap();
            assert!(header.starts_with("POST /v1/messages "));
            let count: usize = header
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                        .map(|(_, v)| v.trim().parse().unwrap())
                })
                .unwrap();
            assert!(count < 4 * 1024 * 1024);
            let mut body = vec![0; count];
            stream.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert!(body.get("dsh_session_log").is_none());
            assert!(body.get("dsh_plugin_packages").is_none());
            requests.push(body);
            std::fs::write(
                evidence.join("mock-requests.json"),
                serde_json::to_vec_pretty(&requests).unwrap(),
            )
            .unwrap();
            let (block, delta, stop) = if requests.len() == 1 {
                (
                    json!({"type":"tool_use","id":"mock_write","name":"write","input":{}}),
                    json!({"type":"input_json_delta","partial_json":json!({"file_path":target,"content":"42\n"}).to_string()}),
                    "tool_use",
                )
            } else {
                (
                    json!({"type":"text","text":""}),
                    json!({"type":"text_delta","text":"MOCK_ONLY: changed answer.txt; independent validation required."}),
                    "end_turn",
                )
            };
            let events = [
                json!({"type":"message_start","message":{"id":"msg_mock","type":"message","role":"assistant","model":"factory-mock","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
                json!({"type":"content_block_start","index":0,"content_block":block}),
                json!({"type":"content_block_delta","index":0,"delta":delta}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":stop,"stop_sequence":null},"usage":{"output_tokens":10}}),
                json!({"type":"message_stop"}),
            ];
            let payload = events
                .iter()
                .map(|v| format!("event: {}\ndata: {}\n\n", v["type"].as_str().unwrap(), v))
                .collect::<String>();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",payload.len(),payload).unwrap();
            stream.flush().unwrap();
        }
        requests.len()
    });
    let credentials = proof.join("mock-credentials.yml");
    std::fs::write(
        &credentials,
        "version: 1\nrefs:\n  DEEPSEEK_API_KEY: sk-factory-mock-no-provider-account\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&credentials, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let config = proof.join("mock-provider.yml");
    std::fs::write(&config,format!("- id: credentials\n  disabled: false\n  config:\n    path: {}\n    watch: false\n- id: agent-default-model\n  config:\n    provider: deepseek-official\n    model: factory-mock\n    reasoningEffort: off\n- id: llm-deepseek\n  config:\n    baseURL: http://127.0.0.1:{port}\n    apiKeyEnv: DEEPSEEK_API_KEY\n    thinking: disabled\n    reasoningEffort: off\n    maxTokens: 1024\n    models:\n      - id: factory-mock\n        contextWindow: 100000\n        maxTokens: 1024\n- id: tool-web\n  disabled: true\n",serde_json::to_string(&credentials).unwrap())).unwrap();
    let plan=serde_json::from_value(json!({"tasks":[{"id":"implement","runtime":"command","command":"implement","prompt":"Change answer.txt to contain 42 and newline. Do not commit."},{"id":"validate","runtime":"command","command":"test","depends_on":["implement"]}]})).unwrap();
    let policy=serde_json::from_value(json!({"commands":{"implement":[env!("CARGO_BIN_EXE_sth-dsh"),"--binary",binary,"--node",node,"--config",config],"test":[fake(),"--validate"]},"workers":1,"max_tasks":2,"task_timeout":60.0,"run_timeout":120.0,"max_output_bytes":4194304})).unwrap();
    let (tx, _rx) = mpsc::channel();
    let result = sth_factory::factory::run(
        &repo,
        &proof.join("run"),
        plan,
        policy,
        Arc::new(AtomicBool::new(false)),
        tx,
    )
    .unwrap();
    std::fs::write(proof.join("result.json"),serde_json::to_vec_pretty(&json!({"summary":result,"real_model_called":false,"provider_account_used":false,"npm_scripts":"disabled"})).unwrap()).unwrap();
    assert_eq!(result.status, "succeeded", "{:?}", result);
    assert_eq!(result.source_unchanged, Some(true));
    assert_eq!(mock.join().unwrap(), 2);
    assert_eq!(
        std::fs::read_to_string(repo.join("answer.txt")).unwrap(),
        "1\n"
    );
}
