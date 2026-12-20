use std::fs;
use sth_factory::{
    factory::{Plan, Policy, Task},
    providers::{Access, CliProvider},
    team,
};

const REVIEWER: &str = "---\r\nname: relecteur\r\ndescription: Relit un changement et signale les bugs\r\ncli: codex\r\naccess: read\r\n---\r\nLis seulement les fichiers indiqués.\r\nRends fichier:ligne pour chaque bug.\r\n";

#[test]
fn member_files_are_parsed_strictly() {
    let member = team::parse("relecteur", REVIEWER).unwrap();
    assert_eq!(
        member.description,
        "Relit un changement et signale les bugs"
    );
    assert_eq!(member.cli, CliProvider::Codex);
    assert_eq!(member.access, Access::Read);
    assert_eq!(
        member.prompt,
        "Lis seulement les fichiers indiqués.\nRends fichier:ligne pour chaque bug."
    );
    let rejected = [
        (
            "relecteur",
            "description: x\ncli: claude\naccess: read\n\nbody",
        ),
        ("Relecteur", REVIEWER),
        ("-relecteur", REVIEWER),
        ("autre", REVIEWER),
        (
            "relecteur",
            "---\ndescription: x\ncli: copilot\naccess: read\n---\nbody",
        ),
        (
            "relecteur",
            "---\ndescription: x\ncli: kimi\naccess: read\n---\nbody",
        ),
        (
            "relecteur",
            "---\ndescription: x\ncli: claude\naccess: all\n---\nbody",
        ),
        (
            "relecteur",
            "---\ndescription: x\ncli: claude\naccess: read\nmodel: opus\n---\nbody",
        ),
        (
            "relecteur",
            "---\ndescription:\ncli: claude\naccess: read\n---\nbody",
        ),
        (
            "relecteur",
            "---\ndescription: x\ncli: claude\naccess: read\n---\n  \n",
        ),
        ("relecteur", "---\ndescription: x\naccess: read\n---\nbody"),
    ];
    for (name, text) in rejected {
        assert!(team::parse(name, text).is_err(), "{name}: {text}");
    }
}

#[test]
fn the_team_folder_is_optional_sorted_and_refuses_links() {
    let root = tempfile::tempdir().unwrap();
    assert!(team::load(root.path()).unwrap().is_empty());
    let dir = root.path().join(".sth/agents");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("relecteur.md"), REVIEWER).unwrap();
    fs::write(
        dir.join("auteur.md"),
        "---\ndescription: Écrit le changement\ncli: claude\naccess: edit\n---\nModifie le code demandé.\n",
    )
    .unwrap();
    fs::write(dir.join("notes.txt"), "ignored").unwrap();
    let names: Vec<_> = team::load(root.path())
        .unwrap()
        .into_iter()
        .map(|member| member.name)
        .collect();
    assert_eq!(names, ["auteur", "relecteur"]);
    fs::write(dir.join("casse.md"), "pas de fiche").unwrap();
    let error = format!("{:#}", team::load(root.path()).unwrap_err());
    assert!(error.contains("casse.md"), "{error}");
    fs::remove_file(dir.join("casse.md")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("relecteur.md"), dir.join("lien.md")).unwrap();
        assert!(team::load(root.path()).is_err());
    }
}

#[test]
fn assigning_a_member_sets_connection_access_and_role() {
    let member = team::parse("relecteur", REVIEWER).unwrap();
    let mut plan: Plan = serde_json::from_value(serde_json::json!({"tasks":[
        {"id":"revue","runtime":"agent","member":"relecteur","prompt":"Relis src/prix.js"},
        {"id":"tests","runtime":"fake","depends_on":["revue"]}
    ]}))
    .unwrap();
    team::assign(&mut plan, std::slice::from_ref(&member), |cli| {
        (cli == CliProvider::Codex).then(|| "codex-perso".to_string())
    })
    .unwrap();
    let task: &Task = &plan.tasks[0];
    assert_eq!(task.agent.as_deref(), Some("codex-perso"));
    assert_eq!(task.access, Some(Access::Read));
    assert!(task.prompt.starts_with("Relis src/prix.js\n\n"));
    assert!(
        task.prompt
            .ends_with("Rends fichier:ligne pour chaque bug.")
    );
    assert!(plan.tasks[1].agent.is_none());
    let mut unknown: Plan = serde_json::from_value(serde_json::json!({"tasks":[
        {"id":"x","runtime":"agent","member":"absent","prompt":"p"}
    ]}))
    .unwrap();
    assert!(
        team::assign(&mut unknown, &[member], |_| Some("c".into()))
            .unwrap_err()
            .to_string()
            .contains("not in .sth/agents")
    );
}

fn fixture_executable() -> String {
    std::env::current_exe()
        .unwrap()
        .into_os_string()
        .into_string()
        .unwrap()
}

fn policy() -> Policy {
    Policy {
        commands: [("tests".to_string(), vec![fixture_executable()])].into(),
        max_tasks: 4,
        ..Policy::default()
    }
}

#[test]
fn the_lead_plans_read_only_with_the_team_and_the_authorized_commands() {
    let members = [team::parse("relecteur", REVIEWER).unwrap()];
    let (plan, planning) = team::lead_run(
        "claude-perso",
        "Corrige le calcul de TVA",
        &members,
        &policy(),
    )
    .unwrap();
    assert_eq!(plan.tasks.len(), 1);
    let lead = &plan.tasks[0];
    assert_eq!(lead.id, team::LEAD_TASK);
    assert_eq!(lead.agent.as_deref(), Some("claude-perso"));
    assert_eq!(lead.access, Some(Access::Read));
    assert!(lead.member.is_none());
    for expected in [
        "Corrige le calcul de TVA",
        "- relecteur (read-only, reports in its final message): Relit un changement et signale les bugs",
        &format!("- tests: {}", fixture_executable()),
        "Use at most 4 tasks",
        "sees only the prompt you write for it",
        "```json",
        "Write your whole answer, the explanation and every task prompt, in the language of the user's request",
        "few sentences of explanation in the language of the user's request",
    ] {
        assert!(lead.prompt.contains(expected), "{expected}");
    }
    assert_eq!((planning.workers, planning.max_tasks), (1, 1));
    assert_eq!(planning.task_timeout, 600.0);
    sth_factory::factory::validate(&plan, &planning).unwrap();
    assert!(team::lead_run("c", "  ", &members, &policy()).is_err());
    assert!(team::lead_run("c", "Fais-le", &[], &policy()).is_err());
}

#[test]
fn the_lead_plan_is_read_from_its_answer_and_checked_before_use() {
    let members = [team::parse("relecteur", REVIEWER).unwrap()];
    let answer = "Je confie la revue au relecteur, puis je lance les tests.\n```json\n{\"tasks\":[{\"id\":\"revue\",\"runtime\":\"agent\",\"member\":\"relecteur\",\"prompt\":\"Relis src/prix.js\"},{\"id\":\"tests\",\"runtime\":\"command\",\"command\":\"tests\",\"depends_on\":[\"revue\"]}]}\n```\n";
    let plan = team::read_plan(answer).unwrap();
    let checked = team::check_plan(&plan, &members, &policy()).unwrap();
    assert_eq!(checked.tasks.len(), 2);
    assert!(
        checked.tasks[0].agent.is_none(),
        "the checked plan stays unresolved"
    );
    assert_eq!(
        team::read_plan("Voici : {\"tasks\":[]} fin").unwrap(),
        serde_json::json!({"tasks":[]})
    );
    assert!(team::read_plan("Aucun plan ici").is_err());
    assert!(team::read_plan("```json\n{\"tasks\": [\n```").is_err());
    let refused = [
        serde_json::json!({"tasks":[{"id":"x","runtime":"agent","member":"absent","prompt":"p"}]}),
        serde_json::json!({"tasks":[{"id":"x","runtime":"agent","agent":"c","prompt":"p"}]}),
        serde_json::json!({"tasks":[{"id":"x","runtime":"fake"}]}),
        serde_json::json!({"tasks":[{"id":"x","runtime":"command","command":"deploy"}]}),
        serde_json::json!({"tasks":[{"id":"x","runtime":"agent","member":"relecteur","prompt":"p","access":"commands"}]}),
        serde_json::json!({"tasks":[{"id":"x","runtime":"agent","member":"relecteur","prompt":"p","extra":1}]}),
        serde_json::json!({"tasks":[
            {"id":"a","runtime":"command","command":"tests"},{"id":"b","runtime":"command","command":"tests"},
            {"id":"c","runtime":"command","command":"tests"},{"id":"d","runtime":"command","command":"tests"},
            {"id":"e","runtime":"command","command":"tests"}
        ]}),
    ];
    for plan in refused {
        assert!(
            team::check_plan(&plan, &members, &policy()).is_err(),
            "{plan}"
        );
    }
}

#[test]
fn claude_members_become_native_subagents_with_their_access_as_tools() {
    let parse = |name: &str, cli: &str, access: &str| {
        team::parse(
            name,
            &format!("---\ndescription: Rôle {name}\ncli: {cli}\naccess: {access}\n---\nConsigne {name}.\n"),
        )
        .unwrap()
    };
    let members = [
        parse("lecteur", "claude", "read"),
        parse("auteur", "claude", "edit"),
        parse("operateur", "claude", "commands"),
        parse("codeur", "codex", "commands"),
    ];
    let agents = team::claude_agents(&members).unwrap();
    assert_eq!(
        agents,
        serde_json::json!({
            "lecteur":{"description":"Rôle lecteur","prompt":"Consigne lecteur.","tools":["Read","Grep","Glob"]},
            "auteur":{"description":"Rôle auteur","prompt":"Consigne auteur.","tools":["Read","Grep","Glob","Edit","Write"]},
            "operateur":{"description":"Rôle operateur","prompt":"Consigne operateur.","tools":["Read","Grep","Glob","Edit","Write","Bash"]}
        })
    );
    assert_eq!(team::claude_agents(&members[3..]), None);
    assert_eq!(team::claude_agents(&[]), None);
}

#[test]
fn claude_agent_files_join_the_team_with_the_access_their_tools_need() {
    let root = tempfile::tempdir().unwrap();
    assert!(team::importable(root.path()).unwrap().is_empty());
    let agents = root.path().join(".claude/agents");
    fs::create_dir_all(&agents).unwrap();
    let agent = |name: &str, head: &str| {
        fs::write(
            agents.join(format!("{name}.md")),
            format!("---\r\nname: {name}\r\n{head}\r\nmodel: sonnet\r\n---\r\n> ⚠️ WARNING: Skill managed by STH. Do not edit manually.\r\n\r\nConsigne {name}.\r\n"),
        )
        .unwrap()
    };
    agent(
        "code-reviewer",
        "description: Reviews code: quality and security\ntools: Read, Grep, Glob, Bash",
    );
    agent(
        "planner",
        "description: \"Plans the work\"\ntools: [\"Read\", \"Grep\", \"mcp__docs__Write_notes\"]\ncolor: blue",
    );
    agent("builder", "description: Builds\ntools: Read, Write, Edit");
    agent("libre", "description: Inherits every tool");
    agent("bloc", "description: >-\n  Folded text\ntools: Read");
    agent("liste", "description: Listed tools\ntools:\n  - Bash");
    agent("Bad_Name", "description: x\ntools: Read");
    fs::write(agents.join("notes.txt"), "ignored").unwrap();
    let listed = || -> Vec<String> {
        team::importable(root.path())
            .unwrap()
            .into_iter()
            .map(|agent| match agent {
                Ok(member) => {
                    assert_eq!(member.cli, CliProvider::Claude);
                    format!("{} {:?}", member.name, member.access)
                }
                Err(error) => format!("{error:#}"),
            })
            .collect()
    };
    let offered = listed();
    assert_eq!(offered.len(), 7, "{offered:?}");
    assert!(offered[0].contains("Bad_Name.md"), "{offered:?}");
    assert!(offered[1].contains("bloc.md: write the description on one line"));
    assert_eq!(offered[2], "builder Edit");
    assert_eq!(offered[3], "code-reviewer Commands");
    assert_eq!(offered[4], "libre Commands");
    assert!(offered[5].contains("liste.md: write the tools on one line"));
    assert_eq!(offered[6], "planner Read");

    for name in ["code-reviewer", "planner"] {
        team::import(root.path(), name).unwrap();
    }
    let members = team::load(root.path()).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].description, "Reviews code: quality and security");
    assert_eq!(members[0].access, Access::Commands);
    assert_eq!(members[0].prompt, "Consigne code-reviewer.");
    assert_eq!(members[1].description, "Plans the work");
    assert_eq!(listed().len(), 5);

    let member = root.path().join(".sth/agents/code-reviewer.md");
    fs::write(&member, "edited by hand").unwrap();
    assert!(team::import(root.path(), "code-reviewer").is_err());
    assert_eq!(fs::read_to_string(&member).unwrap(), "edited by hand");
    fs::remove_file(&member).unwrap();
    for name in ["bloc", "Bad_Name", "../../secret", "absent"] {
        assert!(team::import(root.path(), name).is_err(), "{name}");
    }

    for index in 0..19 {
        fs::write(
            root.path().join(format!(".sth/agents/membre-{index}.md")),
            "---\ndescription: x\ncli: claude\naccess: read\n---\nbody\n",
        )
        .unwrap();
    }
    let error = format!("{:#}", team::import(root.path(), "builder").unwrap_err());
    assert!(error.contains("at most 20"), "{error}");
    assert!(!root.path().join(".sth/agents/builder.md").exists());
}

#[test]
fn ready_reviewers_join_the_team_as_read_only_claude_members() {
    let root = tempfile::tempdir().unwrap();
    for (name, text) in team::READY_MEMBERS {
        let member = team::parse(name, text).unwrap();
        assert_eq!(member.cli, CliProvider::Claude, "{name}");
        assert_eq!(member.access, Access::Read, "{name}");
        assert!(
            member.prompt.contains("Rust"),
            "{name} covers Rust projects"
        );
    }
    let offered: Vec<String> = team::ready(root.path())
        .into_iter()
        .map(|member| member.name)
        .collect();
    assert_eq!(offered, ["erreurs-silencieuses", "revue-securite"]);
    assert!(team::importable(root.path()).unwrap().is_empty());

    team::import(root.path(), "revue-securite").unwrap();
    let members = team::load(root.path()).unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "revue-securite");
    assert_eq!(members[0].access, Access::Read);
    let offered: Vec<String> = team::ready(root.path())
        .into_iter()
        .map(|member| member.name)
        .collect();
    assert_eq!(offered, ["erreurs-silencieuses"]);
    assert!(
        team::import(root.path(), "revue-securite").is_err(),
        "an existing member file is never overwritten"
    );

    // A project agent of the same name wins over the ready member.
    let agents = root.path().join(".claude/agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(
        agents.join("erreurs-silencieuses.md"),
        "---\nname: erreurs-silencieuses\ndescription: Project version\ntools: Read\n---\nConsigne du projet.\n",
    )
    .unwrap();
    team::import(root.path(), "erreurs-silencieuses").unwrap();
    let members = team::load(root.path()).unwrap();
    assert_eq!(members[0].name, "erreurs-silencieuses");
    assert_eq!(members[0].prompt, "Consigne du projet.");
    assert!(team::ready(root.path()).is_empty());
}
