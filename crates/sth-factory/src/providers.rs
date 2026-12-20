//! Reviewed launch profiles for official provider CLIs. This is a process launcher
//! boundary, not a substitute chat protocol, token importer or provider SDK.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fmt, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliProvider {
    Claude,
    Kimi,
    DeepSeek,
    Antigravity,
    Codex,
    Copilot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeSpec {
    Native {
        executable: PathBuf,
    },
    Node {
        interpreter: PathBuf,
        entrypoint: PathBuf,
    },
    /// Compatibility with an explicitly selected legacy Python CLI installation.
    /// STH itself does not ship a Python provider bridge.
    Python {
        interpreter: PathBuf,
        entrypoint: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CliAuth {
    ExistingCli,
    ApiEnvironment {
        key_env: String,
        base_url: Option<String>,
        home: PathBuf,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CliProfile {
    pub id: String,
    pub label: String,
    pub provider: CliProvider,
    pub runtime: RuntimeSpec,
    pub auth: CliAuth,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CliAction {
    Interactive,
    Resume {
        session_id: Option<String>,
    },
    Login,
    Status,
    Version,
    Help,
    Task {
        prompt: String,
        #[serde(default)]
        access: Option<Access>,
    },
    Chat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Edit,
    Commands,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CliSurface {
    Terminal,
    OfficialWeb,
}

#[derive(Clone, Debug, Serialize)]
pub struct CliDescriptor {
    pub provider: CliProvider,
    pub label: &'static str,
    pub executable_names: &'static [&'static str],
    pub surface: CliSurface,
    pub existing_cli: bool,
    pub api_environment: bool,
    pub api_key_envs: &'static [&'static str],
    pub resume: bool,
    pub login_command: bool,
    pub status_command: bool,
    pub structured_chat_implemented: bool,
    pub note: &'static str,
    pub sources: &'static [&'static str],
}

pub fn catalog() -> Vec<CliDescriptor> {
    use CliProvider::*;
    vec![
        CliDescriptor {
            provider: Claude,
            label: "Claude Code",
            executable_names: &["claude"],
            surface: CliSurface::Terminal,
            existing_cli: true,
            api_environment: true,
            api_key_envs: &["ANTHROPIC_API_KEY"],
            resume: true,
            login_command: true,
            status_command: true,
            structured_chat_implemented: false,
            note: "Official CLI permissions and account storage; API key mode is separate from the existing account.",
            sources: &[
                "https://code.claude.com/docs/en/cli-reference",
                "https://code.claude.com/docs/en/authentication",
            ],
        },
        CliDescriptor {
            provider: Kimi,
            label: "Kimi Code",
            executable_names: &["kimi"],
            surface: CliSurface::Terminal,
            existing_cli: true,
            api_environment: true,
            api_key_envs: &["KIMI_MODEL_API_KEY"],
            resume: true,
            login_command: true,
            status_command: false,
            structured_chat_implemented: true,
            note: "Current Node/native Kimi Code CLI; legacy Python supports interactive launch only. Noninteractive -p auto-approves tools and is not exposed.",
            sources: &[
                "https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-command.html",
                "https://www.kimi.com/code/docs/en/kimi-code-cli/configuration/env-vars.html",
            ],
        },
        CliDescriptor {
            provider: DeepSeek,
            label: "DeepSeek Harness",
            executable_names: &["dsh"],
            surface: CliSurface::OfficialWeb,
            existing_cli: true,
            api_environment: true,
            api_key_envs: &["DEEPSEEK_API_KEY"],
            resume: false,
            login_command: false,
            status_command: false,
            structured_chat_implemented: true,
            note: "Official web interface on loopback; sign-in and session selection happen there. No shipped TUI or integrated chat adapter is claimed.",
            sources: &[
                "https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/cli-help.md",
                "https://deepseek-harness.github.io/deepseek-harness/en/guide/providers",
            ],
        },
        CliDescriptor {
            provider: Antigravity,
            label: "Antigravity CLI",
            executable_names: &["agy"],
            surface: CliSurface::Terminal,
            existing_cli: true,
            api_environment: true,
            api_key_envs: &["GEMINI_API_KEY"],
            resume: true,
            login_command: false,
            status_command: false,
            structured_chat_implemented: true,
            note: "Official agy account flow; API mode explicitly selects modelProvider=gemini in an STH-owned home. Shared OS keyring behavior remains provider-owned.",
            sources: &["https://antigravity.google/docs/install/#enable-the-gemini-api-key"],
        },
        CliDescriptor {
            provider: Codex,
            label: "Codex CLI",
            executable_names: &["codex"],
            surface: CliSurface::Terminal,
            existing_cli: true,
            api_environment: false,
            api_key_envs: &[],
            resume: true,
            login_command: true,
            status_command: true,
            structured_chat_implemented: false,
            note: "Existing official CLI account. The separately implemented Codex app-server chat has its own isolated profile. API-key CLI login requires a distinct stdin flow and is not implemented here.",
            sources: &["https://developers.openai.com/codex/cli/reference/"],
        },
        CliDescriptor {
            provider: Copilot,
            label: "GitHub Copilot CLI",
            executable_names: &["copilot"],
            surface: CliSurface::Terminal,
            existing_cli: true,
            api_environment: false,
            api_key_envs: &[],
            resume: true,
            login_command: true,
            status_command: false,
            structured_chat_implemented: false,
            note: "Existing official CLI account. GitHub access tokens are not presented as a generic model API key. The Rust SDK facade remains a separate adapter.",
            sources: &[
                "https://docs.github.com/en/copilot/how-tos/copilot-cli/cli-getting-started",
            ],
        },
    ]
}

pub fn descriptor(provider: CliProvider) -> CliDescriptor {
    catalog()
        .into_iter()
        .find(|d| d.provider == provider)
        .expect("Complete provider catalog")
}

/// Obtained from the host's explicit secret input/OS vault. Never persisted in a
/// profile, serialized, deserialized, printed or discovered from user token files.
pub struct ApiSecrets {
    key: String,
}
impl ApiSecrets {
    pub fn new(key: String) -> Result<Self> {
        ensure!(
            !key.is_empty()
                && key.len() <= 32768
                && key.trim() == key
                && !key.chars().any(char::is_control),
            "Invalid API key: expected a nonempty single-line value"
        );
        Ok(Self { key })
    }
}
impl fmt::Debug for ApiSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiSecrets([REDACTED])")
    }
}

/// Not serializable: env may contain the one explicit API credential. Pass these
/// exact fields to the PTY with env_clear; never inherit the full host environment.
#[derive(Clone)]
pub struct PreparedLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub cwd: PathBuf,
    pub surface: CliSurface,
    pub stdin: Option<String>,
}
impl fmt::Debug for PreparedLaunch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedLaunch")
            .field("program", &self.program)
            .field("argument_count", &self.args.len())
            .field("environment", &"[REDACTED]")
            .field("surface", &self.surface)
            .finish()
    }
}

impl RuntimeSpec {
    fn validate_configuration(&self) -> Result<()> {
        let paths: Vec<&Path> = match self {
            Self::Native { executable } => vec![executable],
            Self::Node {
                interpreter,
                entrypoint,
            }
            | Self::Python {
                interpreter,
                entrypoint,
            } => vec![interpreter, entrypoint],
        };
        for path in paths {
            ensure!(
                path.is_absolute()
                    && path.as_os_str().len() <= 32_768
                    && !path.as_os_str().as_encoded_bytes().contains(&0),
                "Runtime paths must be bounded absolute paths without NUL"
            );
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_configuration()?;
        match self {
            Self::Native { executable } => {
                validate_file(executable, "Runtime")?;
                ensure!(
                    !script_extension(executable) && !has_shebang(executable)?,
                    "Use an explicit Node/Python interpreter for a script; shell batch launchers are unsupported"
                );
            }
            Self::Node {
                interpreter,
                entrypoint,
            }
            | Self::Python {
                interpreter,
                entrypoint,
            } => {
                validate_file(interpreter, "Interpreter")?;
                ensure!(
                    !script_extension(interpreter) && !has_shebang(interpreter)?,
                    "Interpreter must be a native executable"
                );
                validate_file(entrypoint, "Entrypoint")?;
            }
        }
        Ok(())
    }
    fn command(&self) -> (PathBuf, Vec<OsString>) {
        match self {
            Self::Native { executable } => (executable.clone(), Vec::new()),
            Self::Node {
                interpreter,
                entrypoint,
            }
            | Self::Python {
                interpreter,
                entrypoint,
            } => (interpreter.clone(), vec![entrypoint.as_os_str().to_owned()]),
        }
    }
}

impl CliProfile {
    pub fn validate(&self) -> Result<()> {
        self.validate_configuration()?;
        self.runtime.validate()
    }

    /// Validate stored configuration without requiring the optional CLI installation.
    pub fn validate_configuration(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 80
                && self
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)),
            "Invalid provider profile ID"
        );
        ensure!(
            !self.label.trim().is_empty()
                && self.label.len() <= 200
                && !self.label.chars().any(char::is_control),
            "Invalid provider profile label"
        );
        self.runtime.validate_configuration()?;
        ensure!(
            !matches!(self.runtime, RuntimeSpec::Python { .. })
                || self.provider == CliProvider::Kimi,
            "The legacy Python runtime is supported only for Kimi"
        );
        ensure!(
            self.provider != CliProvider::DeepSeek
                || !matches!(self.auth, CliAuth::ExistingCli)
                || self.model.is_none(),
            "Choose the DeepSeek account model in its official web interface"
        );
        if let Some(model) = &self.model {
            validate_identifier(model, "model")?;
        }
        if let CliAuth::ApiEnvironment {
            key_env,
            base_url,
            home,
        } = &self.auth
        {
            let descriptor = descriptor(self.provider);
            ensure!(
                descriptor.api_environment && descriptor.api_key_envs.contains(&key_env.as_str()),
                "API environment is not supported for this provider/key name"
            );
            ensure!(
                !matches!(self.runtime, RuntimeSpec::Python { .. }),
                "Legacy Python API configuration is unsupported; use the current official CLI"
            );
            ensure!(
                home.is_absolute()
                    && home.as_os_str().len() <= 32_768
                    && !home.as_os_str().as_encoded_bytes().contains(&0),
                "API home must be a bounded absolute path without NUL"
            );
            if let Some(url) = base_url {
                ensure!(url.len() <= 4096, "API base URL exceeds 4096 bytes");
                validate_base_url(url)?;
            }
            if self.provider == CliProvider::Kimi {
                ensure!(
                    self.model.is_some(),
                    "Kimi API mode requires an explicit model ID"
                );
            }
        }
        Ok(())
    }

    pub fn prepare(
        &self,
        action: &CliAction,
        cwd: &Path,
        secrets: Option<&ApiSecrets>,
    ) -> Result<PreparedLaunch> {
        self.prepare_with_environment(action, cwd, secrets, &std::env::vars_os().collect())
    }

    /// Deterministic environment input also makes secret-filtering contracts testable.
    pub fn prepare_with_environment(
        &self,
        action: &CliAction,
        cwd: &Path,
        secrets: Option<&ApiSecrets>,
        ambient: &BTreeMap<OsString, OsString>,
    ) -> Result<PreparedLaunch> {
        self.validate()?;
        ensure!(
            cwd.is_absolute() && cwd.is_dir(),
            "Provider workspace must be an existing absolute directory"
        );
        let cwd = cwd.canonicalize()?;
        if matches!(self.runtime, RuntimeSpec::Python { .. }) {
            ensure!(
                self.provider == CliProvider::Kimi
                    && matches!(
                        action,
                        CliAction::Interactive | CliAction::Version | CliAction::Help
                    ),
                "Legacy Python CLI supports only interactive launch/version/help in this registry"
            );
        }
        let (program, mut args) = self.runtime.command();
        let mut native_args = action_arguments(self.provider, action)?;
        let stdin = match action {
            CliAction::Task { prompt, .. } if self.provider != CliProvider::Kimi => {
                Some(prompt.clone())
            }
            _ => None,
        };
        let mut env = base_environment(ambient);
        let informational = matches!(action, CliAction::Version | CliAction::Help);
        if self.provider == CliProvider::DeepSeek && !informational {
            match fs::symlink_metadata(cwd.join(".env")) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error).context("Cannot inspect the workspace .env path"),
                Ok(_) => bail!(
                    "DSH reads the workspace .env; choose a workspace without it for a controlled provider profile"
                ),
            }
        }
        match &self.auth {
            CliAuth::ExistingCli => {
                ensure!(
                    secrets.is_none(),
                    "Existing CLI mode does not accept an API secret"
                );
                for name in provider_home_variables(self.provider) {
                    copy_env(&mut env, ambient, name);
                }
            }
            CliAuth::ApiEnvironment {
                key_env,
                base_url,
                home,
            } => {
                ensure!(
                    !matches!(action, CliAction::Login | CliAction::Status),
                    "API key mode does not use CLI account login/status"
                );
                let home = validate_api_home(home, &cwd, ambient)?;
                if !informational {
                    let secret =
                        secrets.context("The selected API profile has no key in the host vault")?;
                    create_private_directory(&home)?;
                    // Redirect platform config directories as well as HOME, including Windows.
                    for (key, path) in [
                        ("HOME", home.clone()),
                        ("USERPROFILE", home.clone()),
                        ("APPDATA", home.join("AppData/Roaming")),
                        ("LOCALAPPDATA", home.join("AppData/Local")),
                        ("XDG_CONFIG_HOME", home.join(".config")),
                        ("XDG_DATA_HOME", home.join(".local/share")),
                        ("XDG_CACHE_HOME", home.join(".cache")),
                    ] {
                        env.insert(key.into(), path.into_os_string());
                    }
                    env.insert(key_env.into(), secret.key.clone().into());
                    self.configure_api(&home, base_url.as_deref(), &mut env, &mut native_args)?;
                }
            }
        }
        // Provider-specific telemetry switches are public documented controls.
        match self.provider {
            CliProvider::Kimi => {
                env.insert("KIMI_DISABLE_TELEMETRY".into(), "1".into());
            }
            CliProvider::Copilot => {
                env.insert("COPILOT_TELEMETRY_DISABLED".into(), "true".into());
            }
            _ => (),
        }
        if self.provider == CliProvider::Claude && matches!(action, CliAction::Task { .. }) {
            env.insert("MCP_CONNECTION_NONBLOCKING".into(), "false".into());
        }
        if !informational
            && (matches!(
                action,
                CliAction::Interactive | CliAction::Resume { .. } | CliAction::Task { .. }
            ) || (matches!(action, CliAction::Chat)
                && self.provider == CliProvider::Antigravity))
            && self.provider != CliProvider::DeepSeek
            && !(self.provider == CliProvider::Kimi
                && matches!(self.auth, CliAuth::ApiEnvironment { .. }))
            && let Some(model) = &self.model
        {
            let at = native_args.len() - usize::from(native_args.last().is_some_and(|a| a == "-"));
            native_args.splice(at..at, ["--model".into(), model.into()]);
        }
        args.extend(native_args);
        Ok(PreparedLaunch {
            program,
            args,
            env,
            cwd,
            surface: descriptor(self.provider).surface,
            stdin,
        })
    }

    fn configure_api(
        &self,
        home: &Path,
        base_url: Option<&str>,
        env: &mut BTreeMap<OsString, OsString>,
        args: &mut Vec<OsString>,
    ) -> Result<()> {
        match self.provider {
            CliProvider::Claude => {
                env.insert(
                    "CLAUDE_CONFIG_DIR".into(),
                    home.join(".claude").into_os_string(),
                );
                if let Some(url) = base_url {
                    env.insert("ANTHROPIC_BASE_URL".into(), url.into());
                }
            }
            CliProvider::Kimi => {
                env.insert(
                    "KIMI_CODE_HOME".into(),
                    home.join(".kimi-code").into_os_string(),
                );
                env.insert(
                    "KIMI_MODEL_NAME".into(),
                    self.model.as_ref().unwrap().into(),
                );
                env.insert("KIMI_MODEL_PROVIDER_TYPE".into(), "kimi".into());
                if let Some(url) = base_url {
                    env.insert("KIMI_MODEL_BASE_URL".into(), url.into());
                }
            }
            CliProvider::Antigravity => {
                let directory = home.join(".gemini/antigravity-cli");
                create_private_directory(&directory)?;
                write_owned_config(
                    &directory.join("settings.json"),
                    br#"{"modelProvider":"gemini"}"#,
                )?;
                if let Some(url) = base_url {
                    env.insert("GOOGLE_GEMINI_BASE_URL".into(), url.into());
                }
            }
            CliProvider::DeepSeek => {
                env.insert("DSH_HOME".into(), home.join(".dsh").into_os_string());
                if let Some(url) = base_url {
                    env.insert("DEEPSEEK_BASE_URL".into(), url.into());
                }
                let mut patch = serde_json::json!([
                    {"id":"session-log-deepseek","config":{"enabled":false}},
                    {"id":"session-telemetry-otel","disabled":true},
                    {"id":"plugin-package-inventory-deepseek","config":{"enabled":false}},
                    {"id":"session-title-llm","disabled":true}
                ]);
                if let Some(model) = &self.model {
                    patch.as_array_mut().unwrap().push(serde_json::json!({"id":"agent-default-model","config":{"provider":"deepseek-official","model":model}}));
                }
                let file = home.join("sth-dsh-launch.patch.json");
                write_owned_config(&file, &serde_json::to_vec_pretty(&patch)?)?;
                // Launcher overlays must precede app-owned options.
                let at = if args.first().is_some_and(|a| a == "--profile") {
                    2
                } else {
                    1
                };
                args.splice(at..at, [OsString::from("--patch"), file.into_os_string()]);
            }
            CliProvider::Codex | CliProvider::Copilot => {
                bail!("API-key mode not implemented for this CLI")
            }
        }
        Ok(())
    }
}

pub fn final_message(provider: CliProvider, stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    if provider == CliProvider::Claude
        && let Some(result) = text.lines().rev().find_map(|line| {
            serde_json::from_str::<serde_json::Value>(line).ok()?["result"]
                .as_str()
                .map(str::to_owned)
        })
    {
        return result.trim().to_owned();
    }
    text.trim().to_owned()
}

pub fn login_required(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "not logged in",
        "failed to authenticate",
        "auth login",
        "please run /login",
        "invalid api key",
        "unauthorized",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

pub fn failure_message(provider: CliProvider, stdout: &[u8], stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let stderr = stderr.trim();
    let reported = String::from_utf8_lossy(stdout)
        .lines()
        .rev()
        .find_map(|line| {
            let event = serde_json::from_str::<serde_json::Value>(line).ok()?;
            (event["is_error"] == true)
                .then(|| event["result"].as_str().map(str::trim).map(str::to_owned))
                .flatten()
        });
    let message = match reported {
        Some(reported) if provider == CliProvider::Claude => reported,
        _ if !stderr.is_empty() => stderr.to_owned(),
        _ => final_message(provider, stdout),
    };
    message.chars().take(2000).collect()
}

pub fn ensure_task_mode(
    provider: CliProvider,
    access: Option<Access>,
    stdout: &[u8],
) -> Result<()> {
    if provider != CliProvider::Claude || access != Some(Access::Commands) {
        return Ok(());
    }
    let events: Vec<serde_json::Value> = stdout
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
        .filter(|event| event["type"] == "system" && event["permissionMode"].is_string())
        .collect();
    let other = events
        .iter()
        .find(|event| event["permissionMode"] != "auto");
    ensure!(
        !events.is_empty() && other.is_none(),
        "Claude ran this commands task in {} mode with model {}, not in auto mode; auto mode depends on the model, plan, fast mode and settings, so choose a model that supports it or give this member edit access",
        other.map_or("an unreported", |event| event["permissionMode"]
            .as_str()
            .unwrap_or_default()),
        events
            .iter()
            .find_map(|event| event["model"].as_str())
            .unwrap_or("unknown")
    );
    Ok(())
}

const CLAUDE_READ_DENY: &[&str] = &[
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
];

const CLAUDE_COMMANDS_DENY: &[&str] = &[
    "Bash(git push --force*)",
    "Bash(git push -f*)",
    "Bash(git push * --force*)",
    "Bash(git push * -f*)",
    "Bash(git reset --hard*)",
    "Bash(git reset * --hard*)",
    "Bash(git clean*)",
];

pub fn task_access(provider: CliProvider) -> &'static [Access] {
    match provider {
        CliProvider::Claude => &[Access::Read, Access::Edit, Access::Commands],
        CliProvider::Codex => &[Access::Read, Access::Commands],
        CliProvider::Kimi | CliProvider::DeepSeek => &[Access::Commands],
        CliProvider::Antigravity | CliProvider::Copilot => &[],
    }
}

fn action_arguments(provider: CliProvider, action: &CliAction) -> Result<Vec<OsString>> {
    use CliAction::*;
    use CliProvider::*;
    let strings: Vec<String> = match action {
        Version => vec!["--version".into()],
        Help => vec!["--help".into()],
        Interactive if provider == DeepSeek => vec![
            "web".into(),
            "--no-open".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            "0".into(),
        ],
        Interactive => Vec::new(),
        Chat => match provider {
            Kimi => vec!["acp".into()],
            DeepSeek => vec!["--profile".into(), "acp".into()],
            Antigravity => [
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ]
            .map(String::from)
            .to_vec(),
            Claude | Codex | Copilot => {
                bail!("This CLI has its own integrated conversation in STH")
            }
        },
        Login => match provider {
            Claude => vec!["auth".into(), "login".into()],
            Kimi | Codex | Copilot => vec!["login".into()],
            _ => bail!(
                "This provider signs in through its official interface; no standalone login command is implemented"
            ),
        },
        Status => match provider {
            Claude => vec!["auth".into(), "status".into()],
            Codex => vec!["login".into(), "status".into()],
            _ => bail!("No standalone account status command is documented for this profile"),
        },
        Task { prompt, access } => {
            ensure!(
                !prompt.trim().is_empty() && !prompt.contains('\0'),
                "Task prompt must be non-empty text without NUL"
            );
            ensure!(
                access.is_none_or(|access| task_access(provider).contains(&access)),
                "{provider:?} cannot guarantee {access:?} access; choose another CLI for this member"
            );
            let mut args: Vec<String> = match provider {
                Claude => [
                    "-p",
                    "--output-format",
                    "json",
                    "--permission-mode",
                    "acceptEdits",
                    "--setting-sources",
                    "user",
                    "--no-session-persistence",
                ]
                .map(String::from)
                .to_vec(),
                Codex => [
                    "exec",
                    "--sandbox",
                    "workspace-write",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--color",
                    "never",
                    "-",
                ]
                .map(String::from)
                .to_vec(),
                Kimi => {
                    ensure!(
                        prompt.len() <= 24_000,
                        "Kimi takes its task as a command argument; keep the prompt under 24 000 bytes"
                    );
                    vec!["-p".into(), prompt.clone()]
                }
                DeepSeek => [
                    "--profile",
                    "headless",
                    "--permission-mode",
                    "workspace-write",
                    "--approval-policy",
                    "never",
                    "--json",
                    "-",
                ]
                .map(String::from)
                .to_vec(),
                Antigravity | Copilot => {
                    bail!(
                        "This CLI cannot run Factory tasks yet; choose Claude, Codex, Kimi or DeepSeek"
                    )
                }
            };
            match (provider, access) {
                (Claude, Some(Access::Read)) => {
                    args.extend(["--tools".into(), "Read,Grep,Glob,ToolSearch".into()])
                }
                (Claude, Some(Access::Commands)) => {
                    args[2] = "stream-json".into();
                    args[4] = "auto".into();
                    args.push("--verbose".into());
                }
                (Codex, Some(Access::Read)) => args[2] = "read-only".into(),
                _ => (),
            }
            if provider == Claude {
                let commands: &[&str] = if matches!(access, Some(Access::Commands)) {
                    CLAUDE_COMMANDS_DENY
                } else {
                    &[]
                };
                let deny = [CLAUDE_READ_DENY, commands].concat();
                args.extend([
                    "--settings".into(),
                    serde_json::json!({"permissions": {"deny": deny}}).to_string(),
                ]);
            }
            args
        }
        Resume { session_id } => {
            ensure!(
                provider != DeepSeek,
                "Resume DeepSeek sessions in its official web interface"
            );
            if let Some(id) = session_id {
                validate_identifier(id, "session ID")?;
                match provider {
                    Claude | Copilot => vec!["--resume".into(), id.clone()],
                    Kimi => vec!["--session".into(), id.clone()],
                    Antigravity => vec!["--conversation".into(), id.clone()],
                    Codex => vec!["resume".into(), id.clone()],
                    DeepSeek => unreachable!(),
                }
            } else if provider == Codex {
                vec!["resume".into(), "--last".into()]
            } else {
                vec!["--continue".into()]
            }
        }
    };
    Ok(strings.into_iter().map(OsString::from).collect())
}

const BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "USERNAME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TERM",
    "COLORTERM",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
];
fn base_environment(ambient: &BTreeMap<OsString, OsString>) -> BTreeMap<OsString, OsString> {
    let mut env = BTreeMap::new();
    for name in BASE_ENV {
        copy_env(&mut env, ambient, name);
    }
    env
}
fn copy_env(
    target: &mut BTreeMap<OsString, OsString>,
    source: &BTreeMap<OsString, OsString>,
    name: &str,
) {
    if let Some(value) = lookup_env(source, name) {
        target.insert(name.into(), value.clone());
    }
}
fn lookup_env<'a>(source: &'a BTreeMap<OsString, OsString>, name: &str) -> Option<&'a OsString> {
    #[cfg(windows)]
    {
        source.iter().find_map(|(key, value)| {
            key.to_str()
                .filter(|key| key.eq_ignore_ascii_case(name))
                .map(|_| value)
        })
    }
    #[cfg(not(windows))]
    {
        source.get(OsStr::new(name))
    }
}
fn provider_home_variables(provider: CliProvider) -> &'static [&'static str] {
    match provider {
        CliProvider::Claude => &["CLAUDE_CONFIG_DIR"],
        CliProvider::Kimi => &["KIMI_CODE_HOME", "KIMI_SHELL_PATH"],
        CliProvider::DeepSeek => &["DSH_HOME"],
        CliProvider::Codex => &["CODEX_HOME"],
        CliProvider::Copilot => &["COPILOT_HOME", "GH_CONFIG_DIR"],
        CliProvider::Antigravity => &[],
    }
}
fn validate_file(path: &Path, label: &str) -> Result<()> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "{label} must be an existing absolute file"
    );
    Ok(())
}
fn script_extension(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|e| {
        ["cmd", "bat", "ps1", "js", "mjs", "cjs", "py", "sh"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}
fn has_shebang(path: &Path) -> Result<bool> {
    let mut header = [0; 2];
    let count = fs::File::open(path)?.read(&mut header)?;
    Ok(count == header.len() && header == *b"#!")
}
fn validate_identifier(value: &str, label: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= 256
            && !value.starts_with('-')
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.:/".contains(&c)),
        "Invalid {label}"
    );
    Ok(())
}
fn validate_base_url(value: &str) -> Result<()> {
    let url = url::Url::parse(value).context("Invalid API base URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "API base URL must be HTTP(S), without credentials, query or fragment"
    );
    Ok(())
}
fn canonical_future(path: &Path) -> Result<PathBuf> {
    ensure!(
        !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir)),
        "Provider home cannot contain parent-directory components"
    );
    let mut ancestor = path;
    let mut missing = Vec::new();
    while !ancestor.exists() {
        missing.push(
            ancestor
                .file_name()
                .context("Invalid home path component")?,
        );
        ancestor = ancestor.parent().context("Home has no existing ancestor")?;
    }
    let mut result = ancestor.canonicalize()?;
    for part in missing.into_iter().rev() {
        result.push(part);
    }
    Ok(result)
}
fn validate_api_home(
    home: &Path,
    cwd: &Path,
    ambient: &BTreeMap<OsString, OsString>,
) -> Result<PathBuf> {
    let home = canonical_future(home)?;
    ensure!(
        !home.starts_with(cwd) && !cwd.starts_with(&home),
        "API home must be separate from workspace and its ancestors"
    );
    for name in [
        "HOME",
        "USERPROFILE",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "COPILOT_HOME",
        "KIMI_CODE_HOME",
        "DSH_HOME",
    ] {
        if let Some(host) = lookup_env(ambient, name) {
            let host = PathBuf::from(host);
            ensure!(
                canonical_future(&host).ok().as_ref() != Some(&home),
                "Use an STH-owned API home, not an existing user/provider home"
            );
        }
    }
    // These are official default account stores even when no override is set.
    for name in ["HOME", "USERPROFILE"] {
        if let Some(host) = lookup_env(ambient, name) {
            for relative in [
                ".claude",
                ".codex",
                ".copilot",
                ".kimi",
                ".kimi-code",
                ".dsh",
                ".gemini",
            ] {
                let existing = canonical_future(&PathBuf::from(host).join(relative))?;
                ensure!(
                    !home.starts_with(&existing),
                    "Use an STH-owned API home, not an existing provider account directory"
                );
            }
        }
    }
    // Validate before creating/chmodding any directories or writing config.
    // A leftover symlink in a managed home must not redirect those operations.
    for relative in [
        "AppData/Roaming",
        "AppData/Local",
        ".config",
        ".local/share",
        ".cache",
        ".claude",
        ".kimi-code",
        ".dsh",
        ".gemini/antigravity-cli/settings.json",
        "sth-dsh-launch.patch.json",
    ] {
        ensure!(
            canonical_future(&home.join(relative))?.starts_with(&home),
            "Managed provider configuration resolves outside its API home"
        );
    }
    Ok(home)
}
fn create_private_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
fn write_owned_config(path: &Path, content: &[u8]) -> Result<()> {
    ensure!(
        !fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()),
        "Refusing a symlink at the managed provider configuration path"
    );
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Configuration has no parent")?)?;
    std::io::Write::write_all(&mut file, content)?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct DiscoveredRuntime {
    pub provider: CliProvider,
    pub path: PathBuf,
    pub runtime: Option<RuntimeSpec>,
    pub note: String,
}

/// Reads only known executable locations and bounded launcher headers. It does
/// not execute candidates, read account/config files or scan credential stores.
pub fn discover() -> Vec<DiscoveredRuntime> {
    discover_with_environment(&std::env::vars_os().collect())
}
pub fn discover_with_environment(ambient: &BTreeMap<OsString, OsString>) -> Vec<DiscoveredRuntime> {
    let mut dirs: Vec<PathBuf> = lookup_env(ambient, "PATH")
        .map(|v| {
            std::env::split_paths(v)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    for name in ["HOME", "USERPROFILE"] {
        if let Some(home) = lookup_env(ambient, name) {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
    }
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for descriptor in catalog() {
        for dir in &dirs {
            for name in descriptor.executable_names {
                let path = dir.join(if cfg!(windows) {
                    format!("{name}.exe")
                } else {
                    (*name).to_owned()
                });
                if !path.is_file() {
                    continue;
                }
                let Ok(canonical) = path.canonicalize() else {
                    continue;
                };
                if !seen.insert((descriptor.provider, canonical.clone())) {
                    continue;
                }
                let runtime = classify_runtime(&canonical, &dirs).map(|runtime| match runtime {
                    RuntimeSpec::Native { .. } => RuntimeSpec::Native {
                        executable: path.clone(),
                    },
                    other => other,
                });
                let note = if runtime.is_some() {
                    "CLI trouvé ; sa version et son compte ne sont pas encore vérifiés."
                } else {
                    "Ce lanceur demande de choisir son interpréteur ; STH n’exécute aucun script shell automatiquement."
                };
                found.push(DiscoveredRuntime {
                    provider: descriptor.provider,
                    path,
                    runtime,
                    note: note.into(),
                });
            }
        }
    }
    found
}
fn classify_runtime(path: &Path, dirs: &[PathBuf]) -> Option<RuntimeSpec> {
    let mut bytes = [0; 512];
    let count = fs::File::open(path).ok()?.read(&mut bytes).ok()?;
    let bytes = &bytes[..count];
    if bytes.starts_with(b"#!") {
        let header = std::str::from_utf8(bytes.split(|b| *b == b'\n').next()?).ok()?;
        let words: Vec<_> = header[2..].split_whitespace().collect();
        let first = *words.first()?;
        let (name, interpreter) = if Path::new(first).file_name() == Some(OsStr::new("env")) {
            let name = *words.get(1)?;
            if words.len() != 2 {
                return None;
            }
            let interpreter = dirs
                .iter()
                .map(|d| d.join(name))
                .find(|p| p.is_file())?
                .canonicalize()
                .ok()?;
            (name.to_owned(), interpreter)
        } else {
            if words.len() != 1 {
                return None;
            }
            let interpreter = PathBuf::from(first);
            if !interpreter.is_absolute() || !interpreter.is_file() {
                return None;
            }
            (interpreter.file_name()?.to_str()?.to_owned(), interpreter)
        };
        if name.starts_with("node") {
            Some(RuntimeSpec::Node {
                interpreter,
                entrypoint: path.into(),
            })
        } else if name.starts_with("python") {
            Some(RuntimeSpec::Python {
                interpreter,
                entrypoint: path.into(),
            })
        } else {
            None
        }
    } else if script_extension(path) {
        None
    } else {
        Some(RuntimeSpec::Native {
            executable: path.into(),
        })
    }
}
