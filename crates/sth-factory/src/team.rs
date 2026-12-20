use crate::{
    factory::{self, Plan, Policy, Task},
    providers::{Access, CliProvider, task_access},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, fs, io::Write, path::Path};

pub const DIRECTORY: &str = ".sth/agents";
pub const CLAUDE_AGENTS: &str = ".claude/agents";
pub const LEAD_TASK: &str = "chef";
const STH_MANAGED_HEADER: &str = "> ⚠️ WARNING: Skill managed by STH. Do not edit manually.";
const MAX_FILE: u64 = 64 * 1024;
const MAX_MEMBERS: usize = 20;

/// Reviewers STH offers ready to use. They only read, and the Factory adds the review
/// verdict to their task, so a rejected change goes back to the tasks they check.
pub const READY_MEMBERS: &[(&str, &str)] = &[
    (
        "erreurs-silencieuses",
        include_str!("../templates/team/erreurs-silencieuses.md"),
    ),
    (
        "revue-securite",
        include_str!("../templates/team/revue-securite.md"),
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub name: String,
    pub description: String,
    pub cli: CliProvider,
    pub access: Access,
    pub prompt: String,
}

pub fn load(project: &Path) -> Result<Vec<Member>> {
    let dir = project.join(DIRECTORY);
    match fs::symlink_metadata(&dir) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Cannot inspect the team folder"),
        Ok(metadata) => ensure!(metadata.is_dir(), "{DIRECTORY} must be a real folder"),
    }
    let mut members = Vec::new();
    for entry in fs::read_dir(&dir).context("Cannot read the team folder")? {
        let path = entry?.path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_FILE,
            "{} must be a regular file of at most 64 KiB",
            path.display()
        );
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        members.push(
            parse(name, &fs::read_to_string(&path)?)
                .with_context(|| format!("Team member {}", path.display()))?,
        );
    }
    ensure!(
        members.len() <= MAX_MEMBERS,
        "A team holds at most {MAX_MEMBERS} members"
    );
    members.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(members)
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        name.len() <= 64
            && name
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "file names start with a lowercase letter or digit and use lowercase letters, digits and hyphens"
    );
    Ok(())
}

// shortcut: reads one line per front matter field, which every Claude agent file seen so far uses; switch to a YAML parser when a block-style file must be imported.
fn from_claude_agent(text: &str) -> Result<String> {
    let text = text.replace("\r\n", "\n");
    let (head, body) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .context("the agent file must start with front matter between --- lines")?;
    let field = |key: &str| {
        head.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
            .map(str::trim)
    };
    let description = field("description").context("description is required")?;
    let description = ['"', '\'']
        .iter()
        .find_map(|quote| description.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(description);
    ensure!(
        !description.starts_with(['|', '>']),
        "write the description on one line"
    );
    let access = match field("tools") {
        None => "commands",
        Some(tools) => {
            ensure!(!tools.is_empty(), "write the tools on one line");
            let has = |names: &[&str]| {
                tools
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|tool| names.contains(&tool))
            };
            if has(&["Bash"]) {
                "commands"
            } else if has(&["Edit", "Write", "MultiEdit", "NotebookEdit"]) {
                "edit"
            } else {
                "read"
            }
        }
    };
    let body = body.trim();
    let member = format!(
        "---\ndescription: {description}\ncli: claude\naccess: {access}\n---\n{}\n",
        body.strip_prefix(STH_MANAGED_HEADER).unwrap_or(body).trim()
    );
    ensure!(
        member.len() as u64 <= MAX_FILE,
        "the member file would exceed 64 KiB"
    );
    Ok(member)
}

fn claude_agent_member(project: &Path, name: &str) -> Result<(String, Member)> {
    check_name(name)?;
    let path = project.join(CLAUDE_AGENTS).join(format!("{name}.md"));
    let metadata = fs::symlink_metadata(&path)?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_FILE,
        "must be a regular file of at most 64 KiB"
    );
    let text = from_claude_agent(&fs::read_to_string(&path)?)?;
    let member = parse(name, &text)?;
    Ok((text, member))
}

/// Adds a project Claude agent to the team, or a ready STH member when the project has no
/// Claude agent of that name.
pub fn import(project: &Path, name: &str) -> Result<()> {
    let ready = READY_MEMBERS
        .iter()
        .find(|(ready, _)| *ready == name)
        .filter(|_| {
            !project
                .join(CLAUDE_AGENTS)
                .join(format!("{name}.md"))
                .exists()
        });
    let member = match ready {
        Some((_, text)) => (*text).to_owned(),
        None => {
            claude_agent_member(project, name)
                .with_context(|| format!("Claude agent {CLAUDE_AGENTS}/{name}.md"))?
                .0
        }
    };
    ensure!(
        load(project)?.len() < MAX_MEMBERS,
        "A team holds at most {MAX_MEMBERS} members"
    );
    let dir = project.join(DIRECTORY);
    fs::create_dir_all(&dir).context("Cannot create the team folder")?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(format!("{name}.md")))
        .and_then(|mut file| file.write_all(member.as_bytes()))
        .with_context(|| format!("Cannot create team member {name}"))
}

/// Ready STH members that are not on the project's team yet.
pub fn ready(project: &Path) -> Vec<Member> {
    READY_MEMBERS
        .iter()
        .filter(|(name, _)| !project.join(DIRECTORY).join(format!("{name}.md")).exists())
        .filter_map(|(name, text)| parse(name, text).ok())
        .collect()
}

pub fn importable(project: &Path) -> Result<Vec<Result<Member>>> {
    let entries = match fs::read_dir(project.join(CLAUDE_AGENTS)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.context("Cannot read the Claude agents folder")?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let name = path.file_stem().and_then(|stem| stem.to_str());
        if let Some(name) = name
            && path.extension().is_some_and(|extension| extension == "md")
            && !project.join(DIRECTORY).join(format!("{name}.md")).exists()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names
        .iter()
        .map(|name| {
            claude_agent_member(project, name)
                .map(|(_, member)| member)
                .with_context(|| format!("Claude agent {CLAUDE_AGENTS}/{name}.md"))
        })
        .collect())
}

pub fn parse(name: &str, text: &str) -> Result<Member> {
    check_name(name)?;
    let text = text.replace("\r\n", "\n");
    let (head, body) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .context("the file must start with front matter between --- lines")?;
    let (mut description, mut cli, mut access) = (None, None, None);
    for line in head.lines().filter(|line| !line.trim().is_empty()) {
        let (key, value) = line
            .split_once(':')
            .with_context(|| format!("expected key: value, got {line}"))?;
        let value = value.trim();
        match key.trim() {
            "name" => ensure!(value == name, "name {value} must match the file name"),
            "description" => description = Some(value.to_owned()),
            "cli" => {
                cli = Some(match value {
                    "claude" => CliProvider::Claude,
                    "codex" => CliProvider::Codex,
                    "kimi" => CliProvider::Kimi,
                    "deepseek" => CliProvider::DeepSeek,
                    _ => bail!("cli must be claude, codex, kimi or deepseek"),
                })
            }
            "access" => {
                access = Some(match value {
                    "read" => Access::Read,
                    "edit" => Access::Edit,
                    "commands" => Access::Commands,
                    _ => bail!("access must be read, edit or commands"),
                })
            }
            other => bail!("unknown field {other}"),
        }
    }
    let cli = cli.context("cli is required")?;
    let access = access.context("access is required")?;
    ensure!(
        task_access(cli).contains(&access),
        "{cli:?} cannot guarantee {access:?} access"
    );
    let prompt = body.trim().to_owned();
    ensure!(
        !prompt.is_empty(),
        "write the member's instructions after the front matter"
    );
    Ok(Member {
        name: name.to_owned(),
        description: description
            .filter(|description| !description.is_empty())
            .context("description is required")?,
        cli,
        access,
        prompt,
    })
}

pub fn assign(
    plan: &mut Plan,
    members: &[Member],
    connection: impl Fn(CliProvider) -> Option<String>,
) -> Result<()> {
    for task in &mut plan.tasks {
        let Some(name) = &task.member else { continue };
        ensure!(
            task.agent.is_none() && task.access.is_none(),
            "task {} takes its connection and access from team member {name}",
            task.id
        );
        let member = members
            .iter()
            .find(|member| &member.name == name)
            .with_context(|| format!("Team member {name} is not in {DIRECTORY}"))?;
        task.agent = Some(connection(member.cli).with_context(|| {
            format!(
                "Add a {:?} connection in Réglages for team member {name}",
                member.cli
            )
        })?);
        task.access = Some(member.access);
        task.prompt = format!(
            "{}\n\nWork as the team member \"{name}\" with these instructions:\n{}",
            task.prompt, member.prompt
        );
    }
    Ok(())
}

pub fn lead_prompt(goal: &str, members: &[Member], policy: &Policy) -> String {
    let team: String = members
        .iter()
        .map(|member| {
            let access = match member.access {
                Access::Read => "read-only, reports in its final message",
                Access::Edit => "edits files, runs no commands",
                Access::Commands => "edits files and runs commands",
            };
            format!("- {} ({access}): {}\n", member.name, member.description)
        })
        .collect();
    let commands: String = if policy.commands.is_empty() {
        "- none\n".into()
    } else {
        policy
            .commands
            .iter()
            .map(|(name, argv)| format!("- {name}: {}\n", argv.join(" ")))
            .collect()
    };
    format!(
        "Plan an STH Factory run as its lead. Read the repository as much as you need; you cannot change files.

The user wants:
{goal}

Team members. Each one runs once, alone, in its own disposable copy of the repository, and sees only the prompt you write for it:
{team}
Verification commands the operator authorized. One runs in a copy that holds the file changes of the tasks it depends on; success means exit code 0:
{commands}
How to plan:
- Delegate only work worth a separate pass. When one member can do the whole job, plan one task; do not split a modest change into pieces.
- Write each task prompt so it stands alone: the files or areas involved, what to change or check, the constraints, and what its final message must report. A member never sees the user's request, this plan or another member's answer; it only gets the file changes of the tasks it depends on.
- Use depends_on when a task needs another task's file changes. Tasks without a dependency between them run in parallel, so never let two parallel tasks change the same files.
- Read-only members change nothing; their final message is their whole result.
- A read-only task that depends on other members' tasks is a review: it answers PASS or CHANGES, and CHANGES sends its review back to those tasks, which run again (at most {attempts} passes in all). Plan one when the change deserves a second reading.
- When an authorized command or a read-only member can check the result, end with one verification task that depends on the tasks it checks.
- Use at most {max} tasks. Task ids use letters, digits, hyphens and underscores.
- Write your whole answer, the explanation and every task prompt, in the language of the user's request, even when the repository or this brief uses another language.

Answer with your plan as one JSON object in a ```json block, after at most a few sentences of explanation in the language of the user's request:
{{\"tasks\":[
  {{\"id\":\"change\",\"runtime\":\"agent\",\"member\":\"<member name>\",\"prompt\":\"<self-contained brief>\",\"depends_on\":[]}},
  {{\"id\":\"check\",\"runtime\":\"command\",\"command\":\"<command name>\",\"depends_on\":[\"change\"]}}
]}}
",
        goal = goal.trim(),
        max = policy.max_tasks,
        attempts = policy.max_attempts.max(1),
    )
}

pub fn lead_run(
    connection: &str,
    goal: &str,
    members: &[Member],
    policy: &Policy,
) -> Result<(Plan, Policy)> {
    ensure!(
        !goal.trim().is_empty(),
        "Describe what the team should achieve"
    );
    ensure!(
        !members.is_empty(),
        "Add a team member in {DIRECTORY} before asking the lead for a plan"
    );
    let plan = Plan {
        tasks: vec![Task {
            id: LEAD_TASK.into(),
            runtime: "agent".into(),
            depends_on: vec![],
            prompt: lead_prompt(goal, members, policy),
            command: None,
            agent: Some(connection.into()),
            member: None,
            access: Some(Access::Read),
            files: BTreeMap::new(),
            assets: vec![],
        }],
    };
    let planning = Policy {
        workers: 1,
        max_tasks: 1,
        task_timeout: 600.0,
        run_timeout: 600.0,
        ..Policy::default()
    };
    Ok((plan, planning))
}

pub fn read_plan(report: &str) -> Result<Value> {
    let json = match report.rfind("```json") {
        Some(start) => {
            let rest = &report[start + "```json".len()..];
            rest.find("```").map_or(rest, |end| &rest[..end])
        }
        None => {
            let start = report
                .find('{')
                .context("The lead's answer holds no plan")?;
            let end = report
                .rfind('}')
                .context("The lead's answer holds no plan")?;
            ensure!(end > start, "The lead's answer holds no plan");
            &report[start..=end]
        }
    };
    serde_json::from_str(json.trim()).context("The lead's plan is not valid JSON")
}

pub fn check_plan(plan: &Value, members: &[Member], policy: &Policy) -> Result<Plan> {
    let plan: Plan =
        serde_json::from_value(plan.clone()).context("The lead's plan has an unexpected shape")?;
    for task in &plan.tasks {
        ensure!(
            task.runtime == "command" || (task.runtime == "agent" && task.member.is_some()),
            "task {} must be a team member task or an authorized command",
            task.id
        );
    }
    let mut resolved = plan.clone();
    assign(&mut resolved, members, |_| Some(LEAD_TASK.into()))?;
    factory::validate(&resolved, policy)?;
    Ok(plan)
}

pub fn claude_agents(members: &[Member]) -> Option<Value> {
    let agents: serde_json::Map<String, Value> = members
        .iter()
        .filter(|member| member.cli == CliProvider::Claude)
        .map(|member| {
            let tools: &[&str] = match member.access {
                Access::Read => &["Read", "Grep", "Glob"],
                Access::Edit => &["Read", "Grep", "Glob", "Edit", "Write"],
                Access::Commands => &["Read", "Grep", "Glob", "Edit", "Write", "Bash"],
            };
            (
                member.name.clone(),
                serde_json::json!({"description":member.description,"prompt":member.prompt,"tools":tools}),
            )
        })
        .collect();
    (!agents.is_empty()).then_some(Value::Object(agents))
}
