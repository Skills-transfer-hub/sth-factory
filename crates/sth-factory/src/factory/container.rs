//! Optional Linux containers launched through a local Unix Docker socket.
//! No checkout, Docker credentials, Git metadata or host socket is mounted.
use super::*;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    backend: String,
    image: String,
    network: String,
    user: Option<String>,
    memory_mb: u32,
    cpus: f64,
    pids_limit: u32,
    tmp_mb: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            backend: "container".into(),
            image: String::new(),
            network: "none".into(),
            user: None,
            memory_mb: 512,
            cpus: 1.0,
            pids_limit: 128,
            tmp_mb: 64,
        }
    }
}

fn hex_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn validate_image(s: &str) -> bool {
    let digest = if let Some((repo, digest)) = s.split_once('@') {
        if repo.len() > 255
            || !repo
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
        {
            return false;
        }
        digest
    } else {
        s
    };
    digest.strip_prefix("sha256:").is_some_and(hex_digest)
}

impl Settings {
    pub(crate) fn parse(value: &Value) -> Result<Self> {
        let config: Self =
            serde_json::from_value(value.clone()).context("invalid container settings")?;
        ensure!(
            config.backend == "container" && validate_image(&config.image),
            "container image must be pinned by repository@sha256:digest or sha256:image-id"
        );
        ensure!(
            config.network == "none",
            "only network=none is supported in containers"
        );
        ensure!(
            (6..=1_048_576).contains(&config.memory_mb)
                && (0.01..=64.0).contains(&config.cpus)
                && (1..=4096).contains(&config.pids_limit)
                && (1..=65_536).contains(&config.tmp_mb),
            "invalid container resource budget"
        );
        if let Some(user) = &config.user {
            ensure!(
                user.split(':').count() <= 2
                    && user.split(':').all(|value| {
                        value
                            .parse::<u32>()
                            .is_ok_and(|id| id > 0 && id < u32::MAX && id.to_string() == value)
                    }),
                "use a numeric nonroot uid or uid:gid"
            );
        }
        Ok(config)
    }
}

pub(super) struct Docker {
    cli: PathBuf,
    socket: PathBuf,
    config: Settings,
}

impl Docker {
    pub(super) fn for_policy(policy: &Policy) -> Result<Option<Self>> {
        let Some(value) = policy
            .isolation
            .as_ref()
            .filter(|v| v["backend"] == "container")
        else {
            return Ok(None);
        };
        let config = Settings::parse(value)?;
        let cli = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .chain(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(PathBuf::from))
            .map(|dir| dir.join("docker"))
            .find(|path| executable(path))
            .context("Docker CLI not found")?;
        let socket = if let Some(host) = env::var_os("DOCKER_HOST") {
            PathBuf::from(
                host.to_str()
                    .and_then(|s| s.strip_prefix("unix://"))
                    .context("only a local Unix Docker socket is supported")?,
            )
        } else {
            let home = operator_home().unwrap_or_default();
            let runtime = env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .unwrap_or_default();
            [
                PathBuf::from("/var/run/docker.sock"),
                home.join(".docker/run/docker.sock"),
                runtime.join("docker.sock"),
            ]
            .into_iter()
            .find(|p| p.is_absolute() && is_socket(p))
            .context("no local Docker socket found")?
        };
        ensure!(
            socket.is_absolute() && is_socket(&socket),
            "local Docker socket is unavailable"
        );
        let docker = Self {
            cli,
            socket,
            config,
        };
        let info = docker
            .query(&[
                "image",
                "inspect",
                "--format",
                "{{.Os}} {{len .Config.Volumes}}",
                &docker.config.image,
            ])
            .context("Docker image unavailable locally. Automatic pulls are disabled")?;
        ensure!(
            info.trim() == "linux 0",
            "use a Linux image without declared volumes"
        );
        Ok(Some(docker))
    }

    fn prefix(&self) -> Vec<OsString> {
        let mut endpoint = OsString::from("--host=unix://");
        endpoint.push(&self.socket);
        vec![self.cli.clone().into_os_string(), endpoint]
    }

    /// Control requests have their own deadline, including after cancellation.
    /// No user Docker config, ambient proxy, registry token or remote context.
    fn query(&self, args: &[&str]) -> Result<String> {
        let home = tempfile::tempdir()?;
        let mut out = tempfile::tempfile()?;
        let mut err = tempfile::tempfile()?;
        let mut child = Command::new(&self.cli)
            .arg(&self.prefix()[1])
            .args(args)
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .current_dir(home.path())
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(err.try_clone()?)
            .spawn()?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if start.elapsed() >= Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Docker control request timed out");
            }
            thread::sleep(Duration::from_millis(20));
        };
        if !status.success() {
            err.rewind()?;
            let mut reason = String::new();
            err.take(1024).read_to_string(&mut reason)?;
            if args[0] == "container"
                && (reason.contains("No such container") || reason.contains("No such object"))
            {
                return Ok(String::new());
            }
            bail!("Docker {} failed: {}", args[0], reason.trim());
        }
        out.rewind()?;
        let mut answer = String::new();
        out.take(8192).read_to_string(&mut answer)?;
        Ok(answer)
    }

    /// A random name is never sufficient authorization to remove a container.
    /// Also match the private run path, image and label, then use its exact full ID.
    fn cleanup(&self, folder: &Path) -> Result<()> {
        if !folder.join("container-control.json").try_exists()? {
            return Ok(());
        }
        let receipt: Value = serde_json::from_slice(&read_evidence(
            folder,
            Path::new("container-control.json"),
            4096,
        )?)?;
        let name = receipt["name"].as_str().context("missing container name")?;
        ensure!(
            name.strip_prefix("sth-factory-")
                .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                && receipt["image"] == self.config.image,
            "invalid container receipt"
        );
        let expected = owner(folder, name)?;
        let info = self.query(&[
            "container",
            "inspect",
            "--format",
            r#"{{.Id}} {{.Config.Image}} {{index .Config.Labels "io.sth.factory.owner"}}"#,
            name,
        ])?;
        if info.trim().is_empty() {
            return Ok(());
        }
        let parts: Vec<_> = info.split_whitespace().collect();
        ensure!(
            parts.len() == 3
                && hex_digest(parts[0])
                && parts[1] == self.config.image
                && parts[2] == expected,
            "refusing to remove a container with a different owner or image"
        );
        self.query(&["container", "rm", "--force", parts[0]])?;
        Ok(())
    }

    pub(super) fn recover(&self, root: &Path, plan: &Plan) -> Result<()> {
        check_directory(&root.join("tasks"))?;
        for task in &plan.tasks {
            let folder = root.join("tasks").join(&task.id);
            if folder.try_exists()? {
                check_directory(&folder)?;
                self.cleanup(&folder)?;
            }
        }
        Ok(())
    }

    pub(super) fn execute(
        &self,
        context: &ContextRun<'_>,
        argv: &[OsString],
        worktree: &Path,
        folder: &Path,
        input: &[u8],
        deadline: Instant,
    ) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
        let cfg = &self.config;
        let snapshot = folder.join("isolated-workspace");
        let source = snapshot
            .to_str()
            .filter(|s| !s.contains([',', '"', '\r', '\n']))
            .context("the run path cannot be represented as a container mount")?;
        let check = || interrupted(&context.cancel, deadline);
        fs::create_dir(&snapshot)?;
        copy_snapshot(worktree, &snapshot, &check)?;
        let metadata = fs::metadata(worktree)?;
        let uid = if metadata.uid() == 0 {
            1000
        } else {
            metadata.uid()
        };
        let gid = if metadata.gid() == 0 {
            1000
        } else {
            metadata.gid()
        };
        let user = match &cfg.user {
            Some(value) if value.contains(':') => value.clone(),
            Some(value) => format!("{value}:{value}"),
            None => format!("{uid}:{gid}"),
        };
        let name = format!("sth-factory-{}", uuid::Uuid::new_v4().simple());
        let mark = owner(folder, &name)?;
        write_new(
            &folder.join("container-control.json"),
            &serde_json::to_vec(
                &json!({"name":name,"image":cfg.image,"user":user,"network":"none"}),
            )?,
        )?;
        let mut command = self.prefix();
        command.extend(
            [
                "run",
                "--interactive",
                "--rm",
                "--pull=never",
                "--init",
                "--network=none",
                "--read-only",
                "--cap-drop=ALL",
                "--security-opt=no-new-privileges:true",
                "--no-healthcheck",
                "--workdir=/workspace",
                "--env=HOME=/tmp",
                "--env=LANG=C.UTF-8",
                "--env=PYTHONDONTWRITEBYTECODE=1",
                "--env=PATH=/usr/local/bin:/usr/bin:/bin",
            ]
            .map(OsString::from),
        );
        command.extend(
            [
                format!("--name={name}"),
                format!("--label=io.sth.factory.owner={mark}"),
                format!("--user={user}"),
                format!("--memory={}m", cfg.memory_mb),
                format!("--memory-swap={}m", cfg.memory_mb),
                format!("--cpus={}", cfg.cpus),
                format!("--pids-limit={}", cfg.pids_limit),
                format!(
                    "--tmpfs=/tmp:rw,nosuid,nodev,size={}m,mode=1777",
                    cfg.tmp_mb
                ),
                format!("--mount=type=bind,src={source},dst=/workspace,bind-recursive=disabled"),
            ]
            .map(OsString::from),
        );
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            command.push(format!("--env={key}=").into());
        }
        command.extend([
            "--entrypoint".into(),
            argv[0].clone(),
            cfg.image.clone().into(),
        ]);
        command.extend_from_slice(&argv[1..]);
        let outcome = context.process(&command, worktree, input, deadline, Some(folder), None);
        self.cleanup(folder)
            .context("could not confirm container cleanup")
            .context(NoRetry)?;
        let result = outcome?;
        if result.0.success() {
            let collected = folder.join("collected");
            fs::create_dir(&collected)?;
            copy_snapshot(&snapshot, &collected, &check)?;
            // Replace only our own disposable worktree, after a complete import.
            let baseline = folder.join("original-workspace");
            fs::create_dir(&baseline)?;
            for item in fs::read_dir(worktree)? {
                let item = item?;
                if !git_entry(&item.file_name()) {
                    fs::rename(item.path(), baseline.join(item.file_name()))?;
                }
            }
            for item in fs::read_dir(&collected)? {
                let item = item?;
                fs::rename(item.path(), worktree.join(item.file_name()))?;
            }
        }
        Ok(result)
    }
}

fn owner(folder: &Path, name: &str) -> Result<String> {
    let mut bytes = folder
        .canonicalize()?
        .as_os_str()
        .as_encoded_bytes()
        .to_vec();
    bytes.extend_from_slice(name.as_bytes());
    Ok(digest(&bytes))
}

fn git_entry(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy()
        .trim_end_matches([' ', '.'])
        .eq_ignore_ascii_case(".git")
}

/// A new tree, never a merge. Symlink targets are copied as text and never opened.
fn copy_snapshot(from: &Path, to: &Path, check: &impl Fn() -> Result<()>) -> Result<()> {
    check_directory(from)?;
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    let (mut entries, mut total) = (0_usize, 0_u64);
    while let Some((source, dest)) = folders.pop() {
        for item in fs::read_dir(source)? {
            check()?;
            let item = item?;
            let name = item.file_name();
            if git_entry(&name) {
                continue;
            }
            entries += 1;
            ensure!(
                entries <= 100_000,
                "container snapshot exceeds 100000 entries"
            );
            let path = item.path();
            let target = dest.join(name);
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                fs::create_dir(&target)?;
                folders.push((path, target));
            } else if meta.is_symlink() {
                symlink(fs::read_link(path)?, target)?;
            } else {
                ensure!(meta.is_file(), "special file in container snapshot");
                total = total.saturating_add(meta.len());
                ensure!(
                    total <= 1024 * 1024 * 1024,
                    "container snapshot exceeds 1 GiB"
                );
                fs::copy(path, &target)?;
                fs::set_permissions(target, fs::Permissions::from_mode(meta.mode() & 0o777))?;
            }
        }
    }
    Ok(())
}

fn is_socket(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}
