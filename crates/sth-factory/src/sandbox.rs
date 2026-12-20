//! Operating-system sandbox for Factory checks (`command` tasks).
//!
//! The local mode already gives a check a private home, a cleared environment and its own
//! worktree, but the process can still read the operator's files, write anywhere the
//! operator can and reach the network. The `sandbox` mode confines it:
//!
//! - Linux: bubblewrap. The whole system is read-only, the operator's home and the run
//!   folder are replaced by empty folders, `/tmp` is private, the network is cut.
//! - macOS: `sandbox-exec`. Writes are refused outside the task and its private temp directory, the contents
//!   of the operator's home and of the run folder cannot be read, the network is cut.
//!
//! In both cases only the task's worktree and private home stay writable; the run's Git
//! repository, the operator's Rust toolchains and the folders of the programs named by the
//! command stay readable. Agents are not confined here: their CLIs keep their own sandbox.

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// How a check is confined, from the policy's `isolation` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolation {
    Local,
    #[cfg(unix)]
    Container,
    Sandbox {
        network: bool,
        harness_network: bool,
    },
}

pub fn isolation(value: Option<&Value>) -> Result<Isolation> {
    let Some(value) = value else {
        return Ok(Isolation::Local);
    };
    let object = value
        .as_object()
        .context("isolation must be an object such as {\"backend\":\"sandbox\"}")?;
    match object.get("backend").and_then(Value::as_str) {
        None if object.is_empty() => Ok(Isolation::Local),
        Some("local") if object.len() == 1 => Ok(Isolation::Local),
        #[cfg(unix)]
        Some("container") => {
            crate::factory::container::Settings::parse(value)?;
            Ok(Isolation::Container)
        }
        #[cfg(not(unix))]
        Some("container") => bail!("container isolation needs a local Unix Docker socket"),
        Some("sandbox") => {
            ensure!(
                object
                    .keys()
                    .all(|key| matches!(key.as_str(), "backend" | "network" | "harness_network")),
                "unknown sandbox option"
            );
            let network = match object.get("network") {
                None => false,
                Some(Value::Bool(network)) => *network,
                Some(_) => bail!("the sandbox network option must be true or false"),
            };
            ensure!(
                cfg!(any(target_os = "linux", target_os = "macos")),
                "the check sandbox exists on Linux and macOS only; use the local backend here"
            );
            let harness_network = match object.get("harness_network") {
                None => network,
                Some(Value::Bool(value)) => *value,
                Some(_) => bail!("harness_network must be true or false"),
            };
            Ok(Isolation::Sandbox {
                network,
                harness_network,
            })
        }
        _ => bail!(
            "requested isolation is not available: use {{\"backend\":\"local\"}} or {{\"backend\":\"sandbox\"}}"
        ),
    }
}

/// What a confined check may reach.
pub struct Confinement<'a> {
    /// The task's worktree: writable, and the working directory.
    pub worktree: &'a Path,
    /// The task's private home: writable.
    pub home: &'a Path,
    /// The run folder: hidden, except the parts below.
    pub run: &'a Path,
    /// The run's Git repository, which the worktree points to: readable.
    pub repository: &'a Path,
    /// The operator's home: hidden.
    pub operator_home: Option<&'a Path>,
    /// Toolchain folders kept readable, such as RUSTUP_HOME and CARGO_HOME.
    pub readable: &'a [PathBuf],
    pub network: bool,
}

#[derive(Debug, Clone)]
pub struct Sandbox {
    program: PathBuf,
    network: bool,
    harness_network: bool,
}

impl Sandbox {
    /// The OS sandbox, or `None` for local execution or the separate container backend. Fails before any
    /// task starts when the sandbox program is missing.
    pub fn for_policy(isolation_field: Option<&Value>) -> Result<Option<Self>> {
        let Isolation::Sandbox {
            network,
            harness_network,
        } = isolation(isolation_field)?
        else {
            return Ok(None);
        };
        Ok(Some(Self {
            program: program()?,
            network,
            harness_network,
        }))
    }

    pub fn network(&self) -> bool {
        self.network
    }

    pub fn harness_network(&self) -> bool {
        self.harness_network
    }

    /// The command line that runs `argv` inside the sandbox.
    pub fn wrap(&self, argv: &[OsString], confinement: &Confinement) -> Vec<OsString> {
        let mut wrapped = vec![self.program.clone().into_os_string()];
        if cfg!(target_os = "macos") {
            wrapped.push("-p".into());
            wrapped.push(seatbelt_profile(confinement, argv).into());
        } else {
            wrapped.extend(bubblewrap_args(confinement, argv));
        }
        wrapped.extend(argv.iter().cloned());
        wrapped
    }
}

fn program() -> Result<PathBuf> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["/usr/bin/sandbox-exec"]
    } else {
        &["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"]
    };
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .with_context(|| {
            if cfg!(target_os = "macos") {
                "the check sandbox needs /usr/bin/sandbox-exec, which is missing".to_owned()
            } else {
                "the check sandbox needs bubblewrap (bwrap); install it, for example with `sudo apt install bubblewrap`".to_owned()
            }
        })
}

/// Folders holding the programs a command names: its absolute executable and arguments,
/// and the folders of a `PATH=` assignment given to `env`. They stay readable, otherwise a
/// program installed in the operator's home could not start.
pub fn program_folders(argv: &[OsString]) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for arg in argv {
        let text = arg.to_string_lossy();
        if let Some(list) = text.strip_prefix("PATH=") {
            folders.extend(
                std::env::split_paths(list)
                    .filter(|folder| folder.is_absolute() && folder.is_dir()),
            );
        } else {
            let path = Path::new(arg);
            if path.is_absolute()
                && path.is_file()
                && let Some(parent) = path.parent()
            {
                folders.push(parent.to_path_buf());
            }
        }
    }
    folders.sort();
    folders.dedup();
    folders
}

fn readable(confinement: &Confinement, argv: &[OsString]) -> Vec<PathBuf> {
    let mut folders = program_folders(argv);
    folders.extend(confinement.readable.iter().cloned());
    folders.push(confinement.repository.to_path_buf());
    folders.sort();
    folders.dedup();
    folders
}

/// bubblewrap options, before the `--` that precedes the command. Later mounts cover
/// earlier ones, so the hidden folders come first and what stays reachable after.
pub fn bubblewrap_args(confinement: &Confinement, argv: &[OsString]) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--die-with-parent", "--new-session", "--unshare-all"]
        .into_iter()
        .map(OsString::from)
        .collect();
    if confinement.network {
        args.push("--share-net".into());
    }
    let mut mount = |option: &str, path: &Path| {
        args.push(option.into());
        args.push(path.as_os_str().to_owned());
        if option != "--tmpfs" && option != "--dev" && option != "--proc" {
            args.push(path.as_os_str().to_owned());
        }
    };
    mount("--ro-bind", Path::new("/"));
    mount("--dev", Path::new("/dev"));
    mount("--proc", Path::new("/proc"));
    mount("--tmpfs", Path::new("/tmp"));
    if let Some(home) = confinement.operator_home
        && home.is_dir()
        && home != Path::new("/")
    {
        mount("--tmpfs", home);
    }
    mount("--tmpfs", confinement.run);
    for folder in readable(confinement, argv) {
        mount("--ro-bind", &folder);
    }
    mount("--bind", confinement.home);
    mount("--bind", confinement.worktree);
    args.push("--chdir".into());
    args.push(confinement.worktree.as_os_str().to_owned());
    args.push("--".into());
    args
}

fn quoted(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

/// sandbox-exec profile. With several matching rules the last one applies, so each
/// refusal is followed by the exceptions it allows. Reading file metadata stays allowed:
/// tools resolve paths through the operator's home, only the contents are refused.
pub fn seatbelt_profile(confinement: &Confinement, argv: &[OsString]) -> String {
    let subpaths = |paths: &[&Path]| {
        paths
            .iter()
            .map(|path| format!("(subpath {})", quoted(path)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if !confinement.network {
        profile.push_str("(deny network*)\n");
    }
    profile.push_str("(deny file-write*)\n");
    profile.push_str(&format!(
        "(allow file-write* {} (literal \"/dev/null\"))\n",
        subpaths(&[confinement.worktree, confinement.home])
    ));
    let mut hidden = vec![confinement.run];
    if let Some(home) = confinement.operator_home
        && home != Path::new("/")
    {
        hidden.push(home);
    }
    profile.push_str(&format!("(deny file-read-data {})\n", subpaths(&hidden)));
    let readable = readable(confinement, argv);
    let mut allowed: Vec<&Path> = readable.iter().map(PathBuf::as_path).collect();
    allowed.extend([confinement.worktree, confinement.home]);
    profile.push_str(&format!("(allow file-read-data {})\n", subpaths(&allowed)));
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Paths {
        worktree: PathBuf,
        home: PathBuf,
        run: PathBuf,
        repository: PathBuf,
        operator: PathBuf,
    }

    impl Paths {
        fn new(root: &Path) -> Self {
            Self {
                worktree: root.join("run/worktrees/check"),
                home: root.join("run/tasks/check/home"),
                run: root.join("run"),
                repository: root.join("run/repository.git"),
                operator: root.join("operator"),
            }
        }

        fn confinement<'a>(&'a self, readable: &'a [PathBuf]) -> Confinement<'a> {
            Confinement {
                worktree: &self.worktree,
                home: &self.home,
                run: &self.run,
                repository: &self.repository,
                operator_home: Some(&self.operator),
                readable,
                network: false,
            }
        }
    }

    #[test]
    fn policy_rejects_unrecognized_options_and_unpinned_containers() {
        assert_eq!(isolation(None).unwrap(), Isolation::Local);
        assert_eq!(isolation(Some(&json!({}))).unwrap(), Isolation::Local);
        assert_eq!(
            isolation(Some(&json!({"backend":"local"}))).unwrap(),
            Isolation::Local
        );
        for refused in [
            json!({"backend":"container"}),
            json!({"backend":"local","network":true}),
            json!({"backend":"sandbox","network":"yes"}),
            json!({"backend":"sandbox","mounts":["/"]}),
            json!("sandbox"),
        ] {
            assert!(isolation(Some(&refused)).is_err(), "{refused}");
        }
        let sandbox = isolation(Some(&json!({"backend":"sandbox"})));
        let open = isolation(Some(&json!({"backend":"sandbox","network":true})));
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert_eq!(
                sandbox.unwrap(),
                Isolation::Sandbox {
                    network: false,
                    harness_network: false
                }
            );
            assert_eq!(
                open.unwrap(),
                Isolation::Sandbox {
                    network: true,
                    harness_network: true
                }
            );
            assert_eq!(
                isolation(Some(&json!({"backend":"sandbox","harness_network":true}))).unwrap(),
                Isolation::Sandbox {
                    network: false,
                    harness_network: true
                }
            );
        } else {
            assert!(sandbox.is_err() && open.is_err());
        }
    }

    #[test]
    fn programs_named_by_the_command_stay_reachable() {
        let root = tempfile::tempdir().unwrap();
        let [bin, listed, tools] = ["bin", "listed", "tools"].map(|name| root.path().join(name));
        for folder in [&bin, &listed, &tools] {
            std::fs::create_dir(folder).unwrap();
        }
        std::fs::write(bin.join("env"), "").unwrap();
        std::fs::write(tools.join("cargo"), "").unwrap();
        let path = std::env::join_paths([
            listed.clone(),
            root.path().join("missing"),
            PathBuf::from("relative"),
        ])
        .unwrap();
        let mut assignment = OsString::from("PATH=");
        assignment.push(path);
        let argv: Vec<OsString> = vec![
            bin.join("env").into(),
            assignment,
            tools.join("cargo").into(),
            "test".into(),
            root.path().join("absent").into(),
        ];
        let mut expected = vec![bin, listed, tools];
        expected.sort();
        assert_eq!(program_folders(&argv), expected);
    }

    #[test]
    fn bubblewrap_hides_home_and_run_before_binding_the_task_back() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("operator")).unwrap();
        let toolchains = [root.path().join("operator/.rustup")];
        let paths = Paths::new(root.path());
        let mut confinement = paths.confinement(&toolchains);
        let args: Vec<String> = bubblewrap_args(&confinement, &["/bin/true".into()])
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect();
        let at = |value: &str| {
            args.iter()
                .position(|arg| arg == value)
                .unwrap_or_else(|| panic!("{value} missing from {args:?}"))
        };
        assert!(args.contains(&"--unshare-all".into()));
        assert!(!args.contains(&"--share-net".into()));
        let home = root.path().join("operator").display().to_string();
        let run = root.path().join("run").display().to_string();
        let worktree = confinement.worktree.display().to_string();
        assert_eq!(args[at(&home) - 1], "--tmpfs");
        assert_eq!(args[at(&run) - 1], "--tmpfs");
        assert!(at(&home) < at(&toolchains[0].display().to_string()));
        assert!(at(&run) < at(&worktree));
        assert_eq!(args[at(&worktree) - 1], "--bind");
        assert_eq!(&args[args.len() - 3..], ["--chdir", &worktree, "--"]);
        confinement.network = true;
        assert!(bubblewrap_args(&confinement, &[]).contains(&OsString::from("--share-net")));
    }

    #[test]
    fn seatbelt_profile_refuses_network_and_writes_outside_the_task() {
        let root = tempfile::tempdir().unwrap();
        let odd = root.path().join("operator");
        let toolchains = [odd.join("quote\"and\\slash")];
        let paths = Paths::new(root.path());
        let confinement = paths.confinement(&toolchains);
        let profile = seatbelt_profile(&confinement, &[]);
        let lines: Vec<&str> = profile.lines().collect();
        assert_eq!(
            &lines[..3],
            ["(version 1)", "(allow default)", "(deny network*)"]
        );
        assert_eq!(lines[3], "(deny file-write*)");
        assert!(lines[4].starts_with("(allow file-write* (subpath \""));
        assert!(lines[4].contains(&quoted(confinement.worktree)));
        assert!(!lines[4].contains("(subpath \"/private/tmp\")"));
        assert!(lines[5].starts_with("(deny file-read-data"));
        assert!(lines[5].contains(&quoted(&odd)));
        assert!(lines[6].starts_with("(allow file-read-data"));
        assert!(lines[6].contains("quote\\\"and\\\\slash"));
        assert_eq!(lines.len(), 7);
        let open = Confinement {
            network: true,
            ..confinement
        };
        assert!(!seatbelt_profile(&open, &[]).contains("network"));
    }
}
