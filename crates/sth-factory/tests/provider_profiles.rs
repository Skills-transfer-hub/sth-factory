use serde_json::json;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};
use sth_factory::providers::{
    ApiSecrets, CliAction, CliAuth, CliProfile, CliProvider, CliSurface, RuntimeSpec, catalog,
    discover_with_environment,
};

struct Workspace {
    root: tempfile::TempDir,
    cwd: PathBuf,
    home: PathBuf,
    ambient: BTreeMap<OsString, OsString>,
}
impl Workspace {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("project with spaces");
        let home = root.path().join("personal home");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&home).unwrap();
        let ambient = BTreeMap::from([
            ("HOME".into(), home.as_os_str().to_owned()),
            ("USERPROFILE".into(), home.as_os_str().to_owned()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ]);
        Self {
            root,
            cwd,
            home,
            ambient,
        }
    }
    fn profile(&self, provider: CliProvider) -> CliProfile {
        CliProfile {
            id: "fixture-profile".into(),
            label: "Fixture".into(),
            provider,
            runtime: RuntimeSpec::Native {
                executable: std::env::current_exe().unwrap(),
            },
            auth: CliAuth::ExistingCli,
            model: None,
        }
    }
    fn api(&self, provider: CliProvider) -> CliProfile {
        let mut profile = self.profile(provider);
        profile.auth = CliAuth::ApiEnvironment {
            key_env: catalog()
                .into_iter()
                .find(|p| p.provider == provider)
                .unwrap()
                .api_key_envs[0]
                .into(),
            base_url: Some("http://127.0.0.1:8123/v1".into()),
            home: self.root.path().join("managed provider home"),
        };
        profile.model = Some("fixture-model".into());
        profile
    }
}
fn env<'a>(values: &'a BTreeMap<OsString, OsString>, name: &str) -> Option<&'a OsStr> {
    values.get(OsStr::new(name)).map(OsString::as_os_str)
}

#[test]
fn stored_configuration_is_valid_without_runtime_files_but_launch_still_requires_them() {
    let workspace = Workspace::new();
    let mut profile = workspace.api(CliProvider::Claude);
    profile.runtime = RuntimeSpec::Native {
        executable: workspace.root.path().join("uninstalled-cli"),
    };
    assert!(profile.validate_configuration().is_ok());
    assert!(profile.validate().is_err());
    assert!(
        profile
            .prepare_with_environment(
                &CliAction::Interactive,
                &workspace.cwd,
                Some(&ApiSecrets::new("fixture-key".into()).unwrap()),
                &workspace.ambient
            )
            .is_err()
    );
    profile.runtime = RuntimeSpec::Native {
        executable: "relative".into(),
    };
    assert!(profile.validate_configuration().is_err());
    profile.runtime = RuntimeSpec::Native {
        executable: workspace.root.path().join("uninstalled-cli"),
    };
    if let CliAuth::ApiEnvironment { base_url, .. } = &mut profile.auth {
        *base_url = Some("https://user:secret@example.invalid".into());
    }
    assert!(profile.validate_configuration().is_err());
}

#[test]
fn existing_cli_keeps_selected_profile_but_drops_ambient_api_credentials_and_injection() {
    let mut ws = Workspace::new();
    let config = ws.home.join("claude-custom");
    ws.ambient
        .insert("CLAUDE_CONFIG_DIR".into(), config.as_os_str().to_owned());
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "OPENAI_API_KEY",
        "KIMI_MODEL_API_KEY",
        "DEEPSEEK_API_KEY",
        "GEMINI_API_KEY",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "NODE_OPTIONS",
        "PYTHONPATH",
        "BASH_ENV",
        "HTTPS_PROXY",
    ] {
        ws.ambient.insert(name.into(), "DO-NOT-INHERIT".into());
    }
    let profile = ws.profile(CliProvider::Claude);
    let launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, None, &ws.ambient)
        .unwrap();
    assert_eq!(env(&launch.env, "HOME"), Some(ws.home.as_os_str()));
    assert_eq!(
        env(&launch.env, "CLAUDE_CONFIG_DIR"),
        Some(config.as_os_str())
    );
    assert!(!launch.env.values().any(|v| v == "DO-NOT-INHERIT"));
    assert!(launch.args.is_empty());
    assert!(
        profile
            .prepare_with_environment(
                &CliAction::Interactive,
                &ws.cwd,
                Some(&ApiSecrets::new("fixture-key".into()).unwrap()),
                &ws.ambient
            )
            .is_err()
    );
}

#[test]
fn kimi_api_uses_actual_temporary_provider_variables_and_explicit_node_entrypoint() {
    let ws = Workspace::new();
    let mut profile = ws.api(CliProvider::Kimi);
    let script = ws.root.path().join("kimi entrypoint.mjs");
    std::fs::write(&script, "// fixture").unwrap();
    profile.runtime = RuntimeSpec::Node {
        interpreter: std::env::current_exe().unwrap(),
        entrypoint: script.clone(),
    };
    let secret = ApiSecrets::new("fixture-key".into()).unwrap();
    let launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&secret), &ws.ambient)
        .unwrap();
    assert_eq!(launch.args, [script.as_os_str()]);
    assert_eq!(
        env(&launch.env, "KIMI_MODEL_API_KEY"),
        Some(OsStr::new("fixture-key"))
    );
    assert_eq!(
        env(&launch.env, "KIMI_MODEL_NAME"),
        Some(OsStr::new("fixture-model"))
    );
    assert!(env(&launch.env, "KIMI_API_KEY").is_none());
    assert_ne!(env(&launch.env, "HOME"), Some(ws.home.as_os_str()));
    assert_eq!(
        env(&launch.env, "KIMI_DISABLE_TELEMETRY"),
        Some(OsStr::new("1"))
    );
    let encoded = serde_json::to_string(&profile).unwrap();
    assert!(!encoded.contains("fixture-key"));
    assert!(!format!("{secret:?} {launch:?}").contains("fixture-key"));
}

#[test]
fn antigravity_api_selects_native_provider_in_owned_config_without_writing_key() {
    let ws = Workspace::new();
    let profile = ws.api(CliProvider::Antigravity);
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    let launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
        .unwrap();
    let home = PathBuf::from(env(&launch.env, "HOME").unwrap());
    let config = home.join(".gemini/antigravity-cli/settings.json");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(config).unwrap()).unwrap(),
        json!({"modelProvider":"gemini"})
    );
    assert_eq!(
        env(&launch.env, "GEMINI_API_KEY"),
        Some(OsStr::new("fixture-key"))
    );
    assert!(!ws.home.join(".gemini").exists());
    assert!(env(&launch.env, "GOOGLE_API_KEY").is_none());
    assert!(env(&launch.env, "GOOGLE_APPLICATION_CREDENTIALS").is_none());
}

#[test]
fn claude_api_passes_explicit_key_without_disabling_native_agent_features() {
    let ws = Workspace::new();
    let profile = ws.api(CliProvider::Claude);
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    let launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
        .unwrap();
    assert_eq!(launch.args, ["--model", "fixture-model"]);
    assert_eq!(
        env(&launch.env, "ANTHROPIC_API_KEY"),
        Some(OsStr::new("fixture-key"))
    );
    assert!(env(&launch.env, "CLAUDE_CODE_OAUTH_TOKEN").is_none());
}

#[test]
fn deepseek_opens_only_loopback_official_web_and_uses_nonsecret_guard_patch() {
    let ws = Workspace::new();
    let profile = ws.api(CliProvider::DeepSeek);
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    let launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
        .unwrap();
    assert_eq!(launch.surface, CliSurface::OfficialWeb);
    assert_eq!(launch.args[0], "web");
    assert_eq!(launch.args[1], "--patch");
    assert_eq!(
        &launch.args[3..],
        ["--no-open", "--host", "127.0.0.1", "--port", "0"]
    );
    let patch = std::fs::read_to_string(Path::new(&launch.args[2])).unwrap();
    assert!(!patch.contains("fixture-key"));
    assert!(patch.contains("deepseek-official"));
    assert!(patch.contains("session-log-deepseek"));
    std::fs::write(ws.cwd.join(".env"), "DEEPSEEK_API_KEY=other").unwrap();
    assert!(
        profile
            .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
            .is_err()
    );
    assert!(
        profile
            .prepare_with_environment(&CliAction::Version, &ws.cwd, None, &ws.ambient)
            .is_ok()
    );
}

#[test]
fn api_url_key_name_and_profile_input_reject_credential_injection() {
    let ws = Workspace::new();
    let mut profile = ws.api(CliProvider::Claude);
    for bad in [
        "file:///tmp/socket",
        "https://user:password@example.com",
        "https://example.com?api_key=secret",
        "https://example.com/#secret",
        "https://example.com#",
    ] {
        if let CliAuth::ApiEnvironment { base_url, .. } = &mut profile.auth {
            *base_url = Some(bad.into());
        }
        assert!(profile.validate().is_err(), "Accepted invalid base URL");
    }
    if let CliAuth::ApiEnvironment {
        base_url, key_env, ..
    } = &mut profile.auth
    {
        *base_url = None;
        *key_env = "NODE_OPTIONS".into();
    }
    assert!(profile.validate().is_err());
    let mut value = serde_json::to_value(ws.profile(CliProvider::Claude)).unwrap();
    value["api_key"] = json!("must-not-persist");
    assert!(serde_json::from_value::<CliProfile>(value).is_err());
    assert!(ApiSecrets::new("key\ninjected=value".into()).is_err());
}

#[test]
fn unsupported_actions_and_legacy_api_are_explicit_not_silent_fallbacks() {
    let ws = Workspace::new();
    assert!(
        ws.profile(CliProvider::Antigravity)
            .prepare_with_environment(&CliAction::Login, &ws.cwd, None, &ws.ambient)
            .is_err()
    );
    assert!(
        ws.profile(CliProvider::DeepSeek)
            .prepare_with_environment(
                &CliAction::Resume { session_id: None },
                &ws.cwd,
                None,
                &ws.ambient
            )
            .is_err()
    );
    let mut profile = ws.api(CliProvider::Kimi);
    let entry = ws.root.path().join("kimi.py");
    std::fs::write(&entry, "# fixture").unwrap();
    profile.runtime = RuntimeSpec::Python {
        interpreter: std::env::current_exe().unwrap(),
        entrypoint: entry,
    };
    assert!(profile.validate().is_err());
    profile.auth = CliAuth::ExistingCli;
    assert!(
        profile
            .prepare_with_environment(&CliAction::Interactive, &ws.cwd, None, &ws.ambient)
            .is_ok()
    );
    assert!(
        profile
            .prepare_with_environment(&CliAction::Login, &ws.cwd, None, &ws.ambient)
            .is_err()
    );
    assert_eq!(
        catalog()
            .iter()
            .filter(|p| p.structured_chat_implemented)
            .map(|p| p.provider)
            .collect::<Vec<_>>(),
        [
            CliProvider::Kimi,
            CliProvider::DeepSeek,
            CliProvider::Antigravity
        ]
    );
}

#[test]
fn managed_home_rejects_workspace_ancestors_before_filesystem_mutation() {
    let ws = Workspace::new();
    let mut profile = ws.api(CliProvider::Antigravity);
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    for home in [&ws.cwd, ws.cwd.parent().unwrap(), &ws.home] {
        if let CliAuth::ApiEnvironment {
            home: profile_home, ..
        } = &mut profile.auth
        {
            *profile_home = home.to_path_buf();
        }
        assert!(
            profile
                .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
                .is_err()
        );
        assert!(!home.join(".gemini").exists());
    }
}

#[cfg(unix)]
#[test]
fn managed_config_rejects_symlink_escape_before_writing_or_chmodding() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let ws = Workspace::new();
    let profile = ws.api(CliProvider::Antigravity);
    let CliAuth::ApiEnvironment { home, .. } = &profile.auth else {
        unreachable!()
    };
    std::fs::create_dir(home).unwrap();
    let outside = ws.root.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&outside, home.join(".gemini")).unwrap();
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    assert!(
        profile
            .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
            .is_err()
    );
    assert!(!outside.join("antigravity-cli").exists());
    assert_eq!(
        std::fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn rejected_dsh_workspace_does_not_create_api_home() {
    let ws = Workspace::new();
    let profile = ws.api(CliProvider::DeepSeek);
    let CliAuth::ApiEnvironment { home, .. } = &profile.auth else {
        unreachable!()
    };
    std::fs::write(ws.cwd.join(".env"), "NO_SECRET=fixture").unwrap();
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    assert!(
        profile
            .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
            .is_err()
    );
    assert!(!home.exists());
}

#[test]
fn commands_preserve_native_login_status_and_resume_contracts() {
    let ws = Workspace::new();
    for (provider, action, expected) in [
        (CliProvider::Claude, CliAction::Login, vec!["auth", "login"]),
        (
            CliProvider::Claude,
            CliAction::Status,
            vec!["auth", "status"],
        ),
        (CliProvider::Kimi, CliAction::Login, vec!["login"]),
        (
            CliProvider::Kimi,
            CliAction::Resume {
                session_id: Some("session-1".into()),
            },
            vec!["--session", "session-1"],
        ),
        (
            CliProvider::Antigravity,
            CliAction::Resume {
                session_id: Some("session-1".into()),
            },
            vec!["--conversation", "session-1"],
        ),
        (
            CliProvider::Codex,
            CliAction::Resume { session_id: None },
            vec!["resume", "--last"],
        ),
        (
            CliProvider::Codex,
            CliAction::Status,
            vec!["login", "status"],
        ),
        (
            CliProvider::Copilot,
            CliAction::Resume { session_id: None },
            vec!["--continue"],
        ),
    ] {
        let launch = ws
            .profile(provider)
            .prepare_with_environment(&action, &ws.cwd, None, &ws.ambient)
            .unwrap();
        assert_eq!(launch.args, expected);
    }
}

#[test]
fn discovery_reads_public_launcher_metadata_without_running_it_or_reading_tokens() {
    let ws = Workspace::new();
    let bin = ws.root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let name = if cfg!(windows) { "kimi.exe" } else { "kimi" };
    std::fs::write(bin.join(name), b"fake native fixture, not executable").unwrap();
    let mut ambient = ws.ambient.clone();
    ambient.insert("PATH".into(), std::env::join_paths([&bin]).unwrap());
    let candidates = discover_with_environment(&ambient);
    let candidate = candidates
        .iter()
        .find(|c| c.provider == CliProvider::Kimi && c.path.starts_with(&bin))
        .unwrap();
    assert!(candidate.runtime.is_some());
    assert!(candidate.note.contains("pas encore vérifiés"));
    assert!(!ws.home.join(".kimi-code").exists());
}

#[cfg(unix)]
#[test]
fn discovery_keeps_the_stable_link_of_a_self_updating_cli() {
    let ws = Workspace::new();
    let versions = ws.root.path().join("versions");
    let bin = ws.root.path().join("bin");
    std::fs::create_dir(&versions).unwrap();
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(versions.join("2.1.323"), b"fake native fixture").unwrap();
    std::os::unix::fs::symlink(versions.join("2.1.323"), bin.join("claude")).unwrap();
    let mut ambient = ws.ambient.clone();
    ambient.insert("PATH".into(), std::env::join_paths([&bin]).unwrap());
    let candidate = discover_with_environment(&ambient)
        .into_iter()
        .find(|c| c.provider == CliProvider::Claude && c.path.starts_with(&bin))
        .unwrap();
    assert_eq!(
        candidate.runtime,
        Some(RuntimeSpec::Native {
            executable: bin.join("claude")
        })
    );
}

#[test]
fn script_entrypoints_require_an_explicit_native_interpreter() {
    let ws = Workspace::new();
    let script = ws.root.path().join("kimi");
    std::fs::write(&script, "#!/usr/bin/env node\n// fixture").unwrap();
    assert!(
        RuntimeSpec::Native {
            executable: script.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        RuntimeSpec::Node {
            interpreter: std::env::current_exe().unwrap(),
            entrypoint: script.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        RuntimeSpec::Node {
            interpreter: script.clone(),
            entrypoint: script
        }
        .validate()
        .is_err()
    );
}

/// Optional configuration-only check. Run under a network-denying sandbox;
/// never starts the web app, an account flow or a model request.
#[test]
#[ignore = "requires explicit reviewed DSH/Node paths; run with network denied"]
fn real_dsh_parses_prepared_json_overlay_without_mounting_app() {
    let ws = Workspace::new();
    let mut profile = ws.api(CliProvider::DeepSeek);
    profile.runtime = RuntimeSpec::Node {
        interpreter: std::env::var_os("STH_DSH_PROFILE_NODE")
            .expect("explicit Node path")
            .into(),
        entrypoint: std::env::var_os("STH_DSH_PROFILE_BINARY")
            .expect("explicit DSH path")
            .into(),
    };
    let key = ApiSecrets::new("sth-fixture-not-a-real-api-key".into()).unwrap();
    let mut launch = profile
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, Some(&key), &ws.ambient)
        .unwrap();
    let before_app_options = launch
        .args
        .iter()
        .position(|arg| arg == "--no-open")
        .unwrap();
    launch.args.truncate(before_app_options);
    launch.args.push("--dump-config".into());
    let output = std::process::Command::new(&launch.program)
        .args(&launch.args)
        .env_clear()
        .envs(&launch.env)
        .current_dir(&launch.cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "DSH config-only probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
            .replace("sth-fixture-not-a-real-api-key", "[REDACTED]")
    );
    let config = String::from_utf8(output.stdout).unwrap();
    assert!(config.contains("agent-default-model"));
    assert!(config.contains("fixture-model"));
    assert!(config.contains("session-log-deepseek"));
    assert!(!config.contains("sth-fixture-not-a-real-api-key"));
}

#[cfg(windows)]
#[test]
fn windows_environment_keys_preserve_system_paths_case_insensitively() {
    let ws = Workspace::new();
    let ambient = BTreeMap::from([
        ("UserProfile".into(), ws.home.as_os_str().to_owned()),
        ("Path".into(), "C:\\Windows\\System32".into()),
        ("SystemRoot".into(), "C:\\Windows".into()),
        ("Anthropic_Api_Key".into(), "DO-NOT-INHERIT".into()),
    ]);
    let launch = ws
        .profile(CliProvider::Claude)
        .prepare_with_environment(&CliAction::Interactive, &ws.cwd, None, &ambient)
        .unwrap();
    assert_eq!(env(&launch.env, "USERPROFILE"), Some(ws.home.as_os_str()));
    assert_eq!(
        env(&launch.env, "SYSTEMROOT"),
        Some(OsStr::new("C:\\Windows"))
    );
    assert!(env(&launch.env, "PATH").is_some());
    assert!(!launch.env.values().any(|value| value == "DO-NOT-INHERIT"));
}

#[test]
fn factory_task_uses_each_cli_headless_contract() {
    let ws = Workspace::new();
    let task = CliAction::Task {
        prompt: "Fix the price".into(),
        access: None,
    };
    let args = |launch: &sth_factory::providers::PreparedLaunch| {
        launch
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let mut codex = ws.profile(CliProvider::Codex);
    codex.model = Some("gpt-fixture".into());
    let launch = codex
        .prepare_with_environment(&task, &ws.cwd, None, &ws.ambient)
        .unwrap();
    assert_eq!(
        args(&launch),
        [
            "exec",
            "--sandbox",
            "workspace-write",
            "--skip-git-repo-check",
            "--ephemeral",
            "--color",
            "never",
            "--model",
            "gpt-fixture",
            "-"
        ]
    );
    assert_eq!(launch.stdin.as_deref(), Some("Fix the price"));
    assert_eq!(env(&launch.env, "HOME"), Some(ws.home.as_os_str()));
    let launch = ws
        .profile(CliProvider::Kimi)
        .prepare_with_environment(&task, &ws.cwd, None, &ws.ambient)
        .unwrap();
    assert_eq!(args(&launch), ["-p", "Fix the price"]);
    assert_eq!(launch.stdin, None);
    let key = ApiSecrets::new("fixture-key".into()).unwrap();
    let launch = ws
        .api(CliProvider::DeepSeek)
        .prepare_with_environment(&task, &ws.cwd, Some(&key), &ws.ambient)
        .unwrap();
    let deepseek = args(&launch);
    assert_eq!(&deepseek[..3], ["--profile", "headless", "--patch"]);
    assert_eq!(
        &deepseek[4..],
        [
            "--permission-mode",
            "workspace-write",
            "--approval-policy",
            "never",
            "--json",
            "-"
        ]
    );
    assert_eq!(
        env(&launch.env, "DEEPSEEK_API_KEY"),
        Some(OsStr::new("fixture-key"))
    );
    for provider in [CliProvider::Antigravity, CliProvider::Copilot] {
        assert!(
            ws.profile(provider)
                .prepare_with_environment(&task, &ws.cwd, None, &ws.ambient)
                .is_err()
        );
    }
    let huge = CliAction::Task {
        prompt: "x".repeat(30_000),
        access: None,
    };
    assert!(
        ws.profile(CliProvider::Kimi)
            .prepare_with_environment(&huge, &ws.cwd, None, &ws.ambient)
            .is_err()
    );
}

#[test]
fn claude_tasks_wait_for_mcp_servers_before_the_first_request() {
    use sth_factory::providers::Access;
    let ws = Workspace::new();
    let profile = ws.profile(CliProvider::Claude);
    let launch = |action: &CliAction| {
        profile
            .prepare_with_environment(action, &ws.cwd, None, &ws.ambient)
            .unwrap()
            .env
    };
    for access in [None, Some(Access::Read), Some(Access::Commands)] {
        let task = launch(&CliAction::Task {
            prompt: "Review".into(),
            access,
        });
        assert_eq!(
            env(&task, "MCP_CONNECTION_NONBLOCKING"),
            Some(OsStr::new("false"))
        );
    }
    let interactive = launch(&CliAction::Interactive);
    assert!(env(&interactive, "MCP_CONNECTION_NONBLOCKING").is_none());
}

#[test]
fn task_access_is_translated_or_refused_per_cli() {
    use sth_factory::providers::Access;
    let ws = Workspace::new();
    let run = |provider, access| {
        let task = CliAction::Task {
            prompt: "Review".into(),
            access: Some(access),
        };
        let profile = if provider == CliProvider::DeepSeek {
            ws.api(provider)
        } else {
            ws.profile(provider)
        };
        let key = ApiSecrets::new("fixture-key".into()).unwrap();
        let secrets = (provider == CliProvider::DeepSeek).then_some(&key);
        profile
            .prepare_with_environment(&task, &ws.cwd, secrets, &ws.ambient)
            .map(|launch| {
                launch
                    .args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
    };
    let base = "-p --output-format json --permission-mode acceptEdits --setting-sources user --no-session-persistence";
    let secrets = json!({"permissions": {"deny": [
        "Read(**/.env)",
        "Read(**/.env.*)",
        "Read(~/.ssh/**)",
        "Read(**/*.pem)",
        "Read(**/*.key)",
        "Read(**/*.p12)",
        "Read(**/*.pfx)",
        "Read(~/.aws/**)",
        "Read(~/.git-credentials)",
        "Read(~/.npmrc)",
        "Read(**/.npmrc)",
        "Read(**/credentials.json)",
        "Read(**/client_secret*.json)"
    ]}});
    assert_eq!(
        run(CliProvider::Claude, Access::Read).unwrap(),
        format!("{base} --tools Read,Grep,Glob,ToolSearch --settings {secrets}")
    );
    assert_eq!(
        run(CliProvider::Claude, Access::Edit).unwrap(),
        format!("{base} --settings {secrets}")
    );
    let claude = run(CliProvider::Claude, Access::Commands).unwrap();
    let settings = json!({"permissions": {"deny": [
        "Read(**/.env)",
        "Read(**/.env.*)",
        "Read(~/.ssh/**)",
        "Read(**/*.pem)",
        "Read(**/*.key)",
        "Read(**/*.p12)",
        "Read(**/*.pfx)",
        "Read(~/.aws/**)",
        "Read(~/.git-credentials)",
        "Read(~/.npmrc)",
        "Read(**/.npmrc)",
        "Read(**/credentials.json)",
        "Read(**/client_secret*.json)",
        "Bash(git push --force*)",
        "Bash(git push -f*)",
        "Bash(git push * --force*)",
        "Bash(git push * -f*)",
        "Bash(git reset --hard*)",
        "Bash(git reset * --hard*)",
        "Bash(git clean*)"
    ]}});
    assert_eq!(
        claude,
        format!(
            "-p --output-format stream-json --permission-mode auto --setting-sources user --no-session-persistence --verbose --settings {settings}"
        )
    );
    let codex = run(CliProvider::Codex, Access::Read).unwrap();
    assert!(codex.starts_with("exec --sandbox read-only "));
    let codex = run(CliProvider::Codex, Access::Commands).unwrap();
    assert!(codex.starts_with("exec --sandbox workspace-write "));
    assert!(run(CliProvider::Codex, Access::Edit).is_err());
    assert!(run(CliProvider::Kimi, Access::Commands).is_ok());
    assert!(run(CliProvider::DeepSeek, Access::Commands).is_ok());
    for provider in [CliProvider::Kimi, CliProvider::DeepSeek] {
        for access in [Access::Read, Access::Edit] {
            let error = run(provider, access).unwrap_err().to_string();
            assert!(error.contains("cannot guarantee"), "{error}");
        }
    }
}

#[test]
fn claude_commands_tasks_fail_unless_every_reported_mode_is_auto() {
    use sth_factory::providers::{Access, ensure_task_mode};
    let init = |mode: &str| {
        format!(
            "{}\n{}\n{}\n",
            json!({"type": "system", "subtype": "status", "status": null, "permissionMode": mode}),
            json!({"type": "system", "subtype": "init", "model": "claude-haiku-4-5", "permissionMode": mode}),
            json!({"type": "result", "result": "done"})
        )
    };
    let commands = Some(Access::Commands);
    assert!(ensure_task_mode(CliProvider::Claude, commands, init("auto").as_bytes()).is_ok());
    let error = ensure_task_mode(CliProvider::Claude, commands, init("default").as_bytes())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("default mode with model claude-haiku-4-5, not in auto mode"),
        "{error}"
    );
    let left = format!(
        "{}{}\n",
        init("auto"),
        json!({"type": "system", "subtype": "status", "permissionMode": "default"})
    );
    assert!(ensure_task_mode(CliProvider::Claude, commands, left.as_bytes()).is_err());
    assert!(ensure_task_mode(CliProvider::Claude, commands, br#"{"result":"done"}"#).is_err());
    assert!(ensure_task_mode(CliProvider::Claude, Some(Access::Edit), b"plain").is_ok());
    assert!(ensure_task_mode(CliProvider::Claude, None, b"plain").is_ok());
    assert!(ensure_task_mode(CliProvider::Codex, commands, b"plain").is_ok());
}

#[test]
fn a_failed_cli_reports_its_own_error_rather_than_an_empty_stderr() {
    use sth_factory::providers::failure_message;
    let expired = br#"{"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error","result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` to sign in again"}"#;
    assert_eq!(
        failure_message(CliProvider::Claude, expired, b""),
        "Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` to sign in again"
    );
    let logged_out = r#"{"duration_api_ms":0,"terminal_reason":"api_error","is_error":true,"num_turns":1,"subtype":"success","result":"Not logged in · Please run /login","type":"result"}"#;
    assert_eq!(
        failure_message(CliProvider::Claude, logged_out.as_bytes(), b""),
        "Not logged in · Please run /login"
    );
    let fine = br#"{"type":"result","is_error":false,"result":"Done"}"#;
    assert_eq!(
        failure_message(CliProvider::Claude, fine, b" boom \n"),
        "boom"
    );
    assert_eq!(
        failure_message(CliProvider::Codex, b"\nquota exceeded\n", b""),
        "quota exceeded"
    );
    assert_eq!(
        failure_message(CliProvider::Codex, b"", b"x".repeat(3000).as_slice()).len(),
        2000
    );
}

#[test]
fn sign_in_errors_are_recognised_and_other_failures_are_not() {
    use sth_factory::providers::login_required;
    for message in [
        "Not logged in · Please run /login",
        "Failed to authenticate: this login reached its time limit. Run `claude auth login`",
        "401 Unauthorized",
        "Invalid API key",
    ] {
        assert!(login_required(message), "{message}");
    }
    for message in ["refused", "API Error: 529 Overloaded", "timed out"] {
        assert!(!login_required(message), "{message}");
    }
}

#[test]
fn the_final_message_is_read_from_each_cli_output() {
    use sth_factory::providers::final_message;
    let claude = br#"{"type":"result","subtype":"success","is_error":false,"result":"  Fixed prix.js\n","session_id":"s"}"#;
    assert_eq!(final_message(CliProvider::Claude, claude), "Fixed prix.js");
    assert_eq!(
        final_message(CliProvider::Claude, b"not json\n"),
        "not json"
    );
    let stream = format!(
        "{}\n{}\n{}\n",
        json!({"type": "system", "subtype": "init", "permissionMode": "auto"}),
        json!({"type": "assistant", "message": {"content": []}}),
        json!({"type": "result", "subtype": "success", "result": " Ran the tests\n"})
    );
    assert_eq!(
        final_message(CliProvider::Claude, stream.as_bytes()),
        "Ran the tests"
    );
    assert_eq!(
        final_message(CliProvider::Codex, b"\nFinal answer only\n"),
        "Final answer only"
    );
    assert_eq!(
        final_message(CliProvider::Codex, claude),
        String::from_utf8_lossy(claude).trim()
    );
}
