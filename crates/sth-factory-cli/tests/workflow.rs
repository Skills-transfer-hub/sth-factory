use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

fn cli(cwd: &Path, args: &[&str], expected: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_sth-factory"))
        .current_dir(cwd)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(expected),
        "{args:?} {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("missing JSON for {args:?} {stdout}"))
}
fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(repo)
        .args(["-c", "core.hooksPath=", "-c", "commit.gpgSign=false"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_AUTHOR_NAME", "STH Factory")
        .env("GIT_COMMITTER_NAME", "STH Factory")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

#[test]
fn offline_from_retry_to_review_to_local_only_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let data = cli(dir, &["demo", "--output", "example"], 0);
    assert_eq!(data["tasks"]["shipping"]["attempts"], 2);
    assert_eq!(data["tasks"]["guide"]["attempts"], 1);
    assert_eq!(data["attention"], json!(["money", "review"]));
    let path = dir.join("example");
    let repo = &path.join("source");
    let head = git(repo, &["rev-parse", "HEAD"]);
    git(repo, &["add", "README.md"]);
    let status = git(repo, &["status", "--porcelain"]);
    let staged = git(repo, &["write-tree"]);
    let attempt = cli(
        &path,
        &[
            "review",
            "--run-dir",
            "run",
            "--task",
            "boundaries",
            "--attempt",
            "1",
            "--include-logs",
        ],
        0,
    );
    assert_eq!(attempt["latest"], false);
    assert!(
        attempt["attempt"]["stderr"]
            .as_str()
            .unwrap()
            .contains("5000 cents must qualify")
    );
    let html = fs::read_to_string(path.join("review.html")).unwrap();
    assert!(html.contains("Standard shipping is free"));
    assert!(!html.contains(path.to_str().unwrap()));
    assert!(!html.contains("Lower the free shipping threshold"));
    cli(
        &path,
        &[
            "report",
            "--run-dir",
            "run",
            "--output",
            "summary.html",
            "--metadata-only",
        ],
        0,
    );
    let summary = fs::read_to_string(path.join("summary.html")).unwrap();
    for phrase in [
        "Standard shipping is free",
        "The guide includes",
        "must qualify",
    ] {
        assert!(!summary.contains(phrase));
    }
    let report = cli(&path, &["review", "--run-dir", "run"], 0);
    assert_eq!(report["id"], "acceptance");
    assert_eq!(report["changes"]["files"], 2);
    let hash = report["attempt"]["patch"].as_str().unwrap();
    let export = [
        "export",
        "--run-dir",
        "run",
        "--task",
        "acceptance",
        "--output",
        "final.patch",
    ];
    assert_eq!(cli(&path, &export, 0)["sha256"], hash);
    cli(&path, &export, 2);
    let apply = |hash: &str, status| {
        cli(
            &path,
            &[
                "branch",
                "--repo",
                "source",
                "--run-dir",
                "run",
                "--task",
                "acceptance",
                "--name",
                "codex/review",
                "--sha256",
                hash,
            ],
            status,
        )
    };
    apply("wrong", 2);
    let receipt = apply(hash, 0);
    assert_eq!(receipt["pushed"], false);
    apply(hash, 2);
    assert_eq!(git(repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(repo, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(git(repo, &["status", "--porcelain"]), status);
    assert_eq!(git(repo, &["write-tree"]), staged);
    assert_eq!(git(repo, &["rev-parse", "codex/review^"]), head);
    assert!(git(repo, &["show", "codex/review:shipping.json"]).contains("5000"));
    assert!(!git(repo, &["show", "codex/review:README.md"]).contains("Uncommitted"));
    assert_eq!(
        fs::read_to_string(repo.join("notes.txt")).unwrap(),
        "Untracked human work\n"
    );
    assert_eq!(git(repo, &["remote"]), "");
    assert_eq!(
        cli(&path, &["verify", "--run-dir", "run"], 0)["tasks_checked"],
        5
    );
    for f in [
        "boundaries/attempt-1/runtime.stderr",
        "shipping/attempt-1/changes.patch",
        "review/report.md",
        "acceptance/changes.patch",
        "guide/runtime.input.json",
        "shipping/attempt-1/result.json",
    ] {
        let file = path.join("run/tasks").join(f);
        let old = fs::read(&file).unwrap();
        fs::write(&file, b"tampering").unwrap();
        cli(&path, &["verify", "--run-dir", "run"], 2);
        cli(
            &path,
            &[
                "export",
                "--run-dir",
                "run",
                "--task",
                "acceptance",
                "--output",
                "unverified.patch",
            ],
            2,
        );
        assert!(!path.join("unverified.patch").exists());
        fs::write(file, old).unwrap();
    }
}

#[test]
fn loopback_monitor_checks_origin_host_key_and_method() {
    let dir = tempfile::tempdir().unwrap();
    cli(dir.path(), &["demo", "--output", "sample"], 0);
    let mut child = Command::new(env!("CARGO_BIN_EXE_sth-factory"))
        .current_dir(dir.path())
        .args(["--json", "serve", "--run-dir", "sample/run"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let doc: Value = serde_json::from_str(&line).unwrap();
    let (listen, key) = doc["url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .split_once("/#")
        .unwrap();
    assert!(listen.starts_with("127.0.0.1:"));
    let probe = |method: &str, host: &str, token: &str, origin: &str| {
        let mut conn = TcpStream::connect(listen).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(conn,"{method} /snapshot HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n{origin}Connection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
        let mut text = String::new();
        conn.read_to_string(&mut text).unwrap();
        text
    };
    let outcomes = [
        probe("GET", listen, "bad", ""),
        probe("POST", listen, key, ""),
        probe("GET", "other.example", key, ""),
        probe("GET", listen, key, "Origin: http://example.invalid\r\n"),
        probe("GET", listen, key, ""),
    ];
    let _ = child.kill();
    child.wait().unwrap();
    for (response, expected) in outcomes.iter().zip([401, 405, 403, 403, 200]) {
        assert!(response.starts_with(&format!("HTTP/1.1 {expected}")));
        assert!(response.contains("no-store"));
        assert_eq!(response.contains("free_from_cents"), expected == 200);
    }
}

#[test]
#[ignore = "set STH_BIN to explicitly run with an installed local STH CLI"]
fn isolated_sth_library_round_trip() {
    let cli_path = std::env::var_os("STH_BIN").expect("absolute path to sth");
    let sth = Path::new(&cli_path).canonicalize().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = &dir.join("project");
    let home = dir.join("home");
    let config = dir.join("config");
    for folder in [repo, &home, &config] {
        fs::create_dir(folder).unwrap();
    }
    git(repo, &["init", "--quiet"]);
    let mut child = Command::new(&sth)
        .current_dir(repo)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("STH_MCP_LOCAL_ONLY", "1")
        .env("STH_USER_CONFIG_DIR", home.join(".sth"))
        .args(["bridge", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let body = "Temporary local rule. Keep out of the report.";
    let fixture = json!({"jsonrpc":"2.0","id":1,"method":"library.save","params":{"kind":"prompt","title":"Review fixture","body":body,"tags":["factory-test"],"confirmed":true}});
    writeln!(child.stdin.take().unwrap(), "{fixture}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let saved: Value = serde_json::from_slice(&output.stdout).unwrap();
    let id = saved["result"]["id"]
        .as_str()
        .expect("STH fixture unavailable");
    fs::write(repo.join("fixture.txt"), "STH Factory · shipping example\n").unwrap();
    fs::write(
        repo.join("shipping.json"),
        r#"{"free_from_cents":5000,"fee_cents":450}"#,
    )
    .unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "local fixture"]);
    let listing = cli(dir, &["library", "--repo", "project"], 0);
    assert_eq!(listing["references"][0]["id"], id);
    assert!(!listing.to_string().contains(body));
    let policy = json!({"commands":{"verify":[env!("CARGO_BIN_EXE_sth-factory"),"sample-worker","test"]},"sth":{"executable":sth,"allow":[id]}});
    let plan = json!({"tasks":[{"id":"test","runtime":"check","command":"verify","assets":[id]}]});
    fs::write(config.join("plan.json"), plan.to_string()).unwrap();
    fs::write(config.join("policy.json"), policy.to_string()).unwrap();
    let data = cli(
        dir,
        &[
            "run", "--repo", "project", "--config", "config", "--output", "run",
        ],
        0,
    );
    assert_eq!(data["source_unchanged"], true);
    let request: Value =
        serde_json::from_slice(&fs::read(dir.join("run/tasks/test/runtime.input.json")).unwrap())
            .unwrap();
    assert_eq!(request["sth"]["assets"][0]["body"], body);
    assert_eq!(request["sth"]["assets"][0]["id"], id);
    cli(
        dir,
        &["report", "--run-dir", "run", "--output", "review.html"],
        0,
    );
    assert!(
        !fs::read_to_string(dir.join("review.html"))
            .unwrap()
            .contains(body)
    );
    assert_eq!(git(repo, &["status", "--porcelain"]), "");
    let mut denied = plan;
    denied["tasks"][0]["assets"] = json!(["unapproved"]);
    fs::write(config.join("plan.json"), denied.to_string()).unwrap();
    cli(
        dir,
        &[
            "run", "--repo", "project", "--config", "config", "--output", "denied",
        ],
        2,
    );
    assert!(!dir.join("denied").exists());
}

#[test]
fn local_inference_sends_only_selected_files_and_follows_a_read_only_verdict() {
    // A real HTTP server, CLI subprocesses and Git copies. No model or account needed.
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port().to_string();
    let record = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for answer in [
            json!({"report":"draft","content":"first"}),
            json!({"report":"notes.txt needs the second line","verdict":"CHANGES","escalate":false}),
            json!({"report":"included second line","content":"first\nsecond"}),
            json!({"report":"first line should be uppercase","verdict":"CHANGES","escalate":false}),
            json!({"report":"capitalized first line","content":"FIRST\nsecond"}),
            json!({"report":"checked both lines","verdict":"PASS","escalate":true}),
        ] {
            let Some(mut req) = server.recv_timeout(Duration::from_secs(12)).unwrap() else {
                break;
            };
            assert_eq!(req.url(), "/v1/chat/completions");
            assert_eq!(req.method(), &tiny_http::Method::Post);
            assert!(!req.headers().iter().any(|h| h.field.equiv("Authorization")));
            let mut wire = Vec::new();
            req.as_reader().read_to_end(&mut wire).unwrap();
            let mut request: Value = serde_json::from_slice(&wire).unwrap();
            request.sort_all_objects();
            assert_eq!(wire, serde_json::to_vec(&request).unwrap());
            requests.push(request);
            let result = json!({"choices":[{"finish_reason":"stop","message":{"content":answer.to_string()}}],
                "usage":{"prompt_tokens":42,"completion_tokens":12}});
            req.respond(tiny_http::Response::from_string(result.to_string()))
                .unwrap();
        }
        requests
    });
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = dir.join("project");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    fs::write(repo.join("notes.txt"), "old\n").unwrap();
    fs::write(repo.join("style.txt"), "Keep it short.").unwrap();
    fs::write(repo.join("other.txt"), "UNSELECTED-REFERENCE").unwrap();
    fs::write(repo.join(".gitignore"), "/.sth/local/\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "fixture"]);
    fs::write(repo.join("notes.txt"), "my uncommitted changes\n").unwrap();
    let file = repo.join(".sth/local/code/library.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let library = json!({"version":1,"items":[
        {"id":"two","title":"Format","kind":"prompt","body":"PRIVATE EDIT RULE"},
        {"id":"secretary","title":"Another item","kind":"artifact","body":"UNSELECTED-REFERENCE"}
    ]});
    fs::write(&file, library.to_string()).unwrap();
    let listed = cli(dir, &["library", "--repo", "project"], 0);
    assert_eq!(listed["references"].as_array().unwrap().len(), 2);
    assert!(!listed.to_string().contains("PRIVATE EDIT RULE"));
    let args = [
        "init",
        "--repo",
        "project",
        "--destination",
        "rules",
        "--model",
        "local",
        "--goal",
        "Write two lines",
        "--port",
        &port,
        "--edit",
        "notes.txt",
        "--context",
        "style.txt",
        "--asset",
        "two",
        "--review",
    ];
    let result = cli(dir, &args, 0);
    assert_eq!(result["executed"], false);
    assert_eq!(result["tasks"], 2);
    let proposal = cli(dir, &["plan", "--config", "rules", "--repo", "project"], 0);
    assert!(!proposal.to_string().contains("PRIVATE EDIT RULE"));
    assert_eq!(proposal["steps"][0]["assets"], json!(["two"]));
    assert_eq!(proposal["steps"][1]["assets"], json!([]));
    fs::write(
        &file,
        library.to_string().replace("PRIVATE EDIT RULE", "altered"),
    )
    .unwrap();
    cli(
        dir,
        &[
            "run", "--repo", "project", "--config", "rules", "--output", "denied",
        ],
        2,
    );
    assert!(!dir.join("denied").exists());
    fs::write(&file, library.to_string()).unwrap();
    let output = cli(
        dir,
        &[
            "run", "--repo", "project", "--config", "rules", "--output", "run",
        ],
        0,
    );
    let requests = record.join().unwrap();
    assert_eq!(requests.len(), 6);
    for (i, request) in requests.iter().enumerate() {
        assert_eq!(request["model"], "local");
        assert_eq!(request["stream"], false);
        assert!(request.get("tools").is_none());
        let message = request["messages"][1]["content"].as_str().unwrap();
        // The serialized user message is itself model input. Keep the
        // nested STH items in stable order, including on feedback retries.
        let material = message.lines().next().unwrap();
        let mut sorted: Value = serde_json::from_str(material).unwrap();
        sorted.sort_all_objects();
        assert_eq!(material, sorted.to_string());
        assert!(message.contains("Keep it short."));
        assert!(!message.contains("UNSELECTED-REFERENCE"));
        assert_eq!(message.contains("PRIVATE EDIT RULE"), i % 2 == 0);
        assert!(!message.contains("my uncommitted changes"));
        if i % 2 == 1 {
            assert!(message.contains("\"writable\":[]"));
            let material: Value = serde_json::from_str(message).unwrap();
            let goal = material["goal"].as_str().unwrap();
            assert!(goal.contains("Write two lines"));
            assert!(!goal.contains("VERDICT:") && !goal.contains("ESCALATE:"));
            let system = request["messages"][0]["content"].as_str().unwrap();
            assert!(system.contains("JSON") && system.contains("CHANGES"));
            assert!(!system.contains("VERDICT:") && !system.contains("ESCALATE:"));
        }
        if i == 2 || i == 4 {
            assert!(message.contains("notes.txt needs the second line"));
        }
        if i == 4 {
            assert!(message.contains("first line should be uppercase"));
            assert_eq!(message.matches("Your previous, discarded patch").count(), 1);
        }
    }
    assert_eq!(output["tasks"]["change"]["attempts"], 3);
    assert_eq!(output["tasks"]["review"]["attempts"], 3);
    assert!(dir.join("run/tasks/change/sth.json").is_file());
    assert!(!dir.join("run/tasks/review/sth.json").exists());
    assert!(
        !dir.join("run/worktrees/change/.sth/local/code/library.json")
            .exists()
    );
    cli(
        dir,
        &["report", "--run-dir", "run", "--output", "review.html"],
        0,
    );
    assert!(
        !fs::read_to_string(dir.join("review.html"))
            .unwrap()
            .contains("PRIVATE EDIT RULE")
    );
    assert_eq!(output["source_unchanged"], true);
    assert_eq!(output["verified"], true);
    let attention = output["attention"].as_array().unwrap();
    assert!(attention.contains(&json!("no_checks")));
    assert!(attention.contains(&json!("review")));
    let last = cli(dir, &["review", "--run-dir", "run", "--task", "review"], 0);
    assert!(
        last["changes"]["text"]
            .as_str()
            .unwrap()
            .contains("+second")
    );
    assert_eq!(
        fs::read_to_string(repo.join("notes.txt")).unwrap(),
        "my uncommitted changes\n"
    );
}

#[test]
fn local_harness_rejects_malformed_answers_redirects_and_credential_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input.txt");
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port().to_string();
    let invoke = |access: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sth-factory"))
            .args([
                "harness",
                "--model",
                "local",
                "--port",
                &port,
                "--edit",
                "input.txt",
            ])
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let data = json!({"protocol_version":1,"task":{"runtime":"harness","prompt":"edit","access":access}});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(data.to_string().as_bytes())
            .unwrap();
        child
    };
    fs::write(&file, format!("ghp_{}", "0".repeat(36))).unwrap();
    let preflight = invoke("edit").wait_with_output().unwrap();
    assert_eq!(preflight.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&preflight.stderr).contains("potential credentials"));
    assert!(server.try_recv().unwrap().is_none());
    fs::write(&file, "old\n").unwrap();
    assert_eq!(invoke("read").wait().unwrap().code(), Some(2));
    assert!(server.try_recv().unwrap().is_none());
    let replacement = json!({"content":"new","report":"apparently complete"}).to_string();
    for (code, answer) in [
        (307, json!({})),
        (
            200,
            json!({"choices":[{"message":{"content":"unexpected text"}}]}),
        ),
        (
            200,
            json!({"choices":[{"finish_reason":"length","message":{"content":replacement}}]}),
        ),
        (
            200,
            json!({"choices":[{"finish_reason":null,"message":{"content":replacement}}]}),
        ),
        (
            200,
            json!({"choices":[{"finish_reason":"stop","message":{"refusal":"No","content":replacement}}]}),
        ),
        (
            200,
            json!({"choices":[{"finish_reason":"stop","message":{"tool_calls":[{}],"content":replacement}}]}),
        ),
        (
            200,
            json!({"choices":[{"message":{"content":json!({"content":"no","report":"no","tools":[]}).to_string()}}]}),
        ),
    ] {
        let mut child = invoke("edit");
        let req = server
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        let mut response =
            tiny_http::Response::from_string(answer.to_string()).with_status_code(code);
        if code == 307 {
            response.add_header(
                tiny_http::Header::from_bytes("Location", format!("http://127.0.0.1:{port}/other"))
                    .unwrap(),
            );
        }
        req.respond(response).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(2));
        assert!(server.try_recv().unwrap().is_none());
        assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
    }
}

#[test]
fn discovery_lists_only_advertised_ids_in_one_loopback_get() {
    let dir = tempfile::tempdir().unwrap();
    let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let listener = std::thread::spawn(move || {
        for response in [
            tiny_http::Response::from_string(
                json!({"data":[
                {"id":"vendor/model-4b","other":"private"},
                {"id":"default_model"},{"id":"default_model"},{"id":"\u{202e}invalid"},
                {"id":"bad\nid"},{"id":"--review"},{}]})
                .to_string(),
            ),
            tiny_http::Response::from_string("{}"),
            tiny_http::Response::from_string(" ".repeat(512 * 1024 + 1)),
            tiny_http::Response::from_string("{}")
                .with_status_code(302)
                .with_header(
                    tiny_http::Header::from_bytes(
                        "Location",
                        format!("http://127.0.0.1:{port}/other"),
                    )
                    .unwrap(),
                ),
        ] {
            let req = server
                .recv_timeout(Duration::from_secs(8))
                .unwrap()
                .unwrap();
            assert_eq!(req.method(), &tiny_http::Method::Get);
            assert_eq!(req.url(), "/v1/models");
            assert_eq!(req.body_length().unwrap_or_default(), 0);
            assert!(
                req.headers()
                    .iter()
                    .all(|h| !h.field.equiv("Authorization"))
            );
            let _ = req.respond(response);
        }
        assert!(
            server
                .recv_timeout(Duration::from_millis(100))
                .unwrap()
                .is_none()
        );
    });
    let port = port.to_string();
    let args = ["models", "--port", &port];
    let ids = cli(dir.path(), &args, 0);
    assert_eq!(ids["executed"], false);
    assert_eq!(ids["models"], json!(["default_model", "vendor/model-4b"]));
    assert_eq!(ids["skipped"], 4);
    assert!(!ids.to_string().contains("private"));
    for _ in 0..3 {
        assert!(cli(dir.path(), &args, 2)["error"].is_string());
    }
    listener.join().unwrap();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
