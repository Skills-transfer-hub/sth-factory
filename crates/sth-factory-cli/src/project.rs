use super::*;
use clap::{Args, ValueEnum};
use std::collections::BTreeMap;
use sth_factory::{
    providers::{self, Access, ApiSecrets, CliAuth, CliProfile, CliProvider},
    sandbox::Sandbox,
    team,
};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Provider {
    Codex,
    Claude,
    Kimi,
    Deepseek,
}

impl Provider {
    fn profile(self) -> Result<CliProfile> {
        let provider = match self {
            Self::Codex => CliProvider::Codex,
            Self::Claude => CliProvider::Claude,
            Self::Kimi => CliProvider::Kimi,
            Self::Deepseek => CliProvider::DeepSeek,
        };
        let runtime = providers::discover()
            .into_iter()
            .filter(|x| x.provider == provider)
            .find_map(|x| x.runtime)
            .with_context(|| {
                format!(
                    "install the selected {provider:?} CLI first or supply profiles.json manually"
                )
            })?;
        let profile = CliProfile {
            id: "worker".to_owned(),
            label: format!("{provider:?}"),
            provider,
            runtime,
            auth: CliAuth::ExistingCli,
            model: None,
        };
        profile.validate()?;
        Ok(profile)
    }
}

#[derive(Args, Debug)]
pub struct Init {
    /// Git root. Only files committed in HEAD are copied into tasks.
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,
    /// New operator-owned directory outside the project.
    #[arg(long)]
    pub destination: PathBuf,
    /// Goal for a local model or an installed CLI. Without a goal, just test HEAD.
    #[arg(long)]
    goal: Option<String>,
    /// Model ID at the local Chat Completions endpoint.
    #[arg(long, requires = "goal", conflicts_with = "agent")]
    model: Option<String>,
    /// Use a separately installed provider CLI with its existing account.
    #[arg(long, requires = "goal", conflicts_with = "model")]
    agent: Option<Provider>,
    /// Pin a local STH project item for the change worker. Repeat for more.
    #[arg(long, requires = "goal")]
    asset: Vec<String>,
    /// Local model port on 127.0.0.1.
    #[arg(long,default_value_t=1234,value_parser=clap::value_parser!(u16).range(1..))]
    port: u16,
    /// Local model writable text file. Repeat for more.
    #[arg(long, requires = "model")]
    edit: Vec<String>,
    /// Local model read-only text file. Repeat for more.
    #[arg(long, requires = "model")]
    context: Vec<String>,
    /// Add a separate, read-only review in parallel with tests.
    #[arg(long, requires = "goal")]
    review: bool,
    /// Require operating-system isolation of verification commands.
    #[arg(long)]
    sandbox: bool,
    /// Use a local Docker image pinned by digest for an offline project check.
    #[arg(long, requires = "test_bin", conflicts_with_all = ["sandbox", "goal"])]
    container: Option<String>,
    /// Absolute executable inside the container (for example /usr/local/bin/python3).
    #[arg(long, requires = "container")]
    test_bin: Option<String>,
}

fn test_argv(repo: &Path) -> Result<Option<Vec<String>>> {
    let Some(test) = factory::test_command(repo) else {
        return Ok(None);
    };
    factory::resolve_test_command(&test)
        .with_context(|| {
            format!(
                "detected {}, but {} is missing from PATH",
                test.join(" "),
                test[0]
            )
        })
        .map(Some)
}

pub fn git_root(repo: &Path) -> Result<(PathBuf, String)> {
    let repo = repo
        .canonicalize()
        .context("repository directory does not exist")?;
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("git")
            .current_dir(&repo)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .context("Git is required on PATH")?;
        ensure!(
            out.status.success(),
            "choose a Git repository with at least one commit"
        );
        Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
    };
    ensure!(
        Path::new(&git(&["rev-parse", "--show-toplevel"])?).canonicalize()? == repo,
        "use the root of the Git project"
    );
    let head = git(&["rev-parse", "--verify", "HEAD"])?;
    Ok((repo, head))
}

pub fn external_directory(destination: &Path, repo: &Path) -> Result<PathBuf> {
    let dest = std::path::absolute(destination)?;
    let parent = dest
        .parent()
        .context("missing parent directory")?
        .canonicalize()
        .context("create the parent directory first")?;
    ensure!(
        !parent.starts_with(repo),
        "choose a new directory outside the source repository"
    );
    let path = parent.join(dest.file_name().context("missing directory name")?);
    fresh_directory(&path)?;
    Ok(path)
}

pub fn library(path: &Path) -> Result<Value> {
    let (repo, base) = git_root(path)?;
    let references = factory::library::read(&repo)?
        .into_values()
        .map(|item| {
            if let Ok(hash) = item.sha256() {
                json!({"id":item.id, "title":item.title, "kind":item.kind,"sha256":hash})
            } else {
                json!({"unavailable":true})
            }
        })
        .collect::<Vec<_>>();
    Ok(json!({"repository":repo,"base":base,"references":references,"executed":false}))
}

pub fn init(options: Init) -> Result<Value> {
    let (repo, base) = git_root(&options.repo)?;
    ensure!(
        options.goal.is_none() || options.model.is_some() || options.agent.is_some(),
        "a goal needs --model with --edit, or --agent"
    );
    let test = if let Some(program) = options.test_bin {
        let mut command =
            factory::test_command(&repo).context("no project test command detected")?;
        command[0] = program;
        Some(command)
    } else {
        test_argv(&repo)?
    };
    let mut profiles = vec![];
    let mut policy = Policy {
        task_timeout: 600.0,
        run_timeout: 1800.0,
        workers: 2,
        max_attempts: if options.goal.is_some() { 3 } else { 1 },
        ..Policy::default()
    };
    if options.sandbox {
        policy.isolation = Some(json!({"backend":"sandbox"}));
        Sandbox::for_policy(policy.isolation.as_ref())?;
    }
    if let Some(image) = options.container {
        policy.isolation = Some(json!({"backend":"container","network":"none","image":image}));
    }
    let mut tasks = vec![];
    if let (Some(goal), Some(provider)) = (options.goal.as_deref(), options.agent) {
        let profile = provider.profile()?;
        let access = if profile.provider == CliProvider::Claude {
            Access::Edit
        } else {
            Access::Commands
        };
        tasks.push(json!({"id":"change","runtime":"agent","agent":profile.id,"prompt":goal,"access":access}));
        if options.review {
            ensure!(
                providers::task_access(profile.provider).contains(&Access::Read),
                "that CLI cannot enforce a read-only review"
            );
            let prompt = format!(
                "Review the actual change against this goal and report any required fixes. {goal}"
            );
            tasks.push(json!({"id":"review","runtime":"agent","agent":profile.id,"prompt":prompt,"access":"read","depends_on":["change"]}));
        }
        profiles.push(profile);
    }
    if let Some(command) = test.as_ref() {
        policy.commands.insert("tests".into(), command.clone());
        let parents = if options.goal.is_some() {
            vec!["change"]
        } else {
            vec![]
        };
        tasks.push(json!({"id":"tests","runtime":"check","command":"tests","depends_on":parents}));
    }
    let (mut plan, mut policy) = if let Some(model) = options.model {
        let local = factory::local::LocalModel {
            model,
            port: options.port,
            edit: options.edit,
            context: options.context,
        };
        local.prepare(
            &std::env::current_exe()?,
            options.goal.as_deref().context("goal missing")?,
            options.review,
            test.clone(),
            options.sandbox,
        )?
    } else {
        ensure!(
            !tasks.is_empty(),
            "no test target detected. Supply a goal and --agent or --model, or author a plan and an operator policy"
        );
        let plan: Plan = serde_json::from_value(json!({"tasks":tasks}))?;
        factory::validate(&plan, &policy)?;
        (plan, policy)
    };
    if !options.asset.is_empty() {
        let pins = factory::library::pin(&repo, &options.asset)?;
        factory::library::attach(&mut plan, &mut policy, pins)?;
    }
    let dest = external_directory(&options.destination, &repo)?;
    save_json(&dest.join("plan.json"), &plan)?;
    save_json(&dest.join("policy.json"), &policy)?;
    if !profiles.is_empty() {
        save_json(&dest.join("profiles.json"), &profiles)?;
    }
    Ok(
        json!({"config":dest,"base":base,"tasks":plan.tasks.len(),"tests":test,"executed":false,"warning":if test.is_none(){"No independent tests detected. Add an authorized check to the plan."}else{"Review the commands in policy.json before running."}}),
    )
}

pub struct Prepared {
    pub plan: Plan,
    pub policy: Policy,
    pub profiles: BTreeMap<String, CliProfile>,
}

impl Prepared {
    pub fn load(repo: &Path, dir: &Path) -> Result<Self> {
        let dir = dir.canonicalize().context("config directory not found")?;
        ensure!(
            !dir.starts_with(repo),
            "keep the operator configuration outside the project"
        );
        let mut plan: Plan = load_json(&dir, "plan.json")?;
        let policy: Policy = load_json(&dir, "policy.json")?;
        if let Some(bridge) = &policy.sth {
            bridge.check_project(repo)?;
        }
        let mut profiles = BTreeMap::new();
        if dir.join("profiles.json").try_exists()? {
            let items: Vec<CliProfile> = load_json(&dir, "profiles.json")?;
            for profile in items {
                profile.validate()?;
                ensure!(
                    profiles.insert(profile.id.clone(), profile).is_none(),
                    "duplicate agent profile ID"
                );
            }
        }
        if plan.tasks.iter().any(|task| task.member.is_some()) {
            team::assign(&mut plan, &team::load(repo)?, |provider| {
                profiles
                    .values()
                    .find(|p| p.provider == provider)
                    .map(|p| p.id.clone())
            })?;
        }
        factory::validate(&plan, &policy)?;
        Sandbox::for_policy(policy.isolation.as_ref())?;
        for task in &plan.tasks {
            if let Some(id) = &task.agent {
                let profile = profiles
                    .get(id)
                    .with_context(|| format!("missing profile {id} in profiles.json"))?;
                let supported = providers::task_access(profile.provider);
                ensure!(
                    !supported.is_empty() && task.access.is_none_or(|a| supported.contains(&a)),
                    "unsupported access for {id}"
                );
            }
            if let Some(command) = &task.command
                && !policy
                    .isolation
                    .as_ref()
                    .is_some_and(|v| v["backend"] == "container")
            {
                let registry = if task.is_check() {
                    &policy.commands
                } else {
                    &policy.harnesses
                };
                let exe = Path::new(&registry[command][0]);
                ensure!(
                    factory::executable(exe),
                    "{} is missing or not executable",
                    exe.display()
                );
            }
        }
        Ok(Self {
            plan,
            policy,
            profiles,
        })
    }

    pub fn describe(&self) -> Result<Value> {
        let mut levels = BTreeMap::<&str, usize>::new();
        let mut steps = vec![];
        for i in factory::topological(&self.plan)? {
            let t = &self.plan.tasks[i];
            let stage = t
                .depends_on
                .iter()
                .map(|p| levels[p.as_str()])
                .max()
                .unwrap_or(0)
                + 1;
            levels.insert(&t.id, stage);
            steps.push(
                json!({"id":t.id,"runtime":t.runtime,"stage":stage,"depends_on":t.depends_on,
                "command":t.command,"agent":t.agent,"access":t.access,"assets":t.assets}),
            );
        }
        Ok(json!({"steps":steps,"policy":self.policy,"executed":false}))
    }

    pub fn controls(&self) -> Result<factory::Controls> {
        let mut agents = BTreeMap::new();
        for id in self
            .plan
            .tasks
            .iter()
            .filter_map(|task| task.agent.as_ref())
        {
            let profile = self.profiles[id].clone();
            let secrets = match &profile.auth {
                CliAuth::ExistingCli => None,
                CliAuth::ApiEnvironment { key_env, .. } => Some(ApiSecrets::new(
                    std::env::var(key_env).with_context(|| format!("{key_env} is not set"))?,
                )?),
            };
            agents.insert(id.clone(), factory::Agent { profile, secrets });
        }
        Ok(factory::Controls {
            agents: Arc::new(agents),
            ..Default::default()
        })
    }
}

pub fn doctor(repo: &Path, config: Option<&Path>) -> Result<Value> {
    let (root, base) = git_root(repo)?;
    let tools: Vec<_> = providers::discover()
        .into_iter()
        .filter(|d| !providers::task_access(d.provider).is_empty())
        .collect();
    let prepared = config.map(|p| Prepared::load(&root, p)).transpose()?;
    if let Some(checked) = &prepared {
        factory::check_environment(&checked.policy)?;
    }
    let detected = factory::test_command(&root);
    let isolation = Sandbox::for_policy(Some(&json!({"backend":"sandbox"}))).is_ok();
    Ok(
        json!({"repository":root,"base":base,"tests":detected,"profiles":tools,
        "sandbox_installed":isolation,"config_checked":prepared.is_some(),"auth_checked":false,"executed":false}),
    )
}
