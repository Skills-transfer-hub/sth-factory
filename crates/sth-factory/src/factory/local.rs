//! The CLI and the native application prepare the same inspectable local plan.
//! No filesystem edits, inference or project command is performed here.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct LocalModel {
    pub model: String,
    pub port: u16,
    pub edit: Vec<String>,
    pub context: Vec<String>,
}

pub fn safe_name(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.starts_with('-')
            && path.len() <= 512
            && !path.contains(['\\', ':'])
            && !path.chars().any(char::is_control),
        "provide a relative text file path using /"
    );
    ensure!(
        path.split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(['.', ' '])),
        "dotfiles, hidden directories and ambiguous file names are excluded"
    );
    ensure!(
        Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "invalid relative path"
    );
    let name = path.rsplit('/').next().unwrap().to_ascii_lowercase();
    ensure!(
        !matches!(
            name.as_str(),
            "credentials"
                | "credentials.json"
                | "id_rsa"
                | "id_ed25519"
                | "secrets.json"
                | "secret"
                | "token"
                | "passwd"
                | "auth.json"
        ) && !name.starts_with("client_secret")
            && ![
                ".pem",
                ".key",
                ".p12",
                ".pfx",
                ".jks",
                ".keystore",
                ".env",
                ".kdbx"
            ]
            .iter()
            .any(|e| name.ends_with(e)),
        "credential files are excluded from local inference"
    );
    Ok(())
}

impl LocalModel {
    /// Also used for untrusted IDs advertised by an optional loopback server.
    pub fn valid_model_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 200
            && id.trim() == id
            && !id.starts_with('-')
            && !id.chars().any(|ch| {
                ch.is_control()
                    || matches!(ch,
                '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')
            })
            && !crate::diffscan::contains_secret(id)
    }

    pub fn validate(&self, review: bool) -> Result<()> {
        ensure!(self.port != 0, "invalid local model port");
        ensure!(Self::valid_model_id(&self.model), "invalid model ID");
        ensure!(
            review || !self.edit.is_empty(),
            "select at least one --edit file for a change"
        );
        let mut names = BTreeSet::new();
        for path in self.edit.iter().chain(&self.context) {
            safe_name(path)?;
            ensure!(names.insert(path.to_lowercase()), "duplicate file {path}");
        }
        ensure!((1..=32).contains(&names.len()), "select 1 to 32 files");
        Ok(())
    }

    fn argv(&self, executable: &str, review: bool) -> Vec<String> {
        let mut args = vec![
            executable.into(),
            "harness".into(),
            "--port".into(),
            self.port.to_string(),
            "--model".into(),
            self.model.clone(),
        ];
        for name in &self.edit {
            args.extend(["--edit".into(), name.clone()]);
        }
        for name in &self.context {
            args.extend(["--context".into(), name.clone()]);
        }
        if review {
            args.push("--review".into());
        }
        args
    }

    /// The only network-enabled command in this policy is our own loopback
    /// harness. A separate check gets no network in sandbox mode.
    pub fn prepare(
        &self,
        executable: &Path,
        goal: &str,
        review: bool,
        tests: Option<Vec<String>>,
        sandbox: bool,
    ) -> Result<(Plan, Policy)> {
        self.validate(false)?;
        ensure!(
            executable.is_absolute() && executable.is_file(),
            "the STH Factory CLI is missing. Build or install all workspace binaries together"
        );
        ensure!(
            !goal.trim().is_empty() && !crate::diffscan::contains_secret(goal),
            "provide a goal without credentials"
        );
        let binary = executable
            .to_str()
            .context("the harness path is not UTF-8")?;
        let mut policy = Policy {
            task_timeout: 600.0,
            run_timeout: 1800.0,
            workers: 2,
            max_attempts: 3,
            ..Policy::default()
        };
        if sandbox {
            policy.isolation = Some(json!({"backend":"sandbox","harness_network":true}));
            Sandbox::for_policy(policy.isolation.as_ref())?;
        }
        let mut tasks = vec![
            json!({"id":"change","runtime":"harness","command":"edit","prompt":goal,"access":"edit"}),
        ];
        policy
            .harnesses
            .insert("edit".into(), self.argv(binary, false));
        if review {
            policy
                .harnesses
                .insert("review".into(), self.argv(binary, true));
            let prompt = format!(
                "Review the actual change against this goal and report any required fixes. {goal}"
            );
            tasks.push(json!({"id":"review","runtime":"harness","command":"review","prompt":prompt,"access":"read","depends_on":["change"]}));
        }
        if let Some(argv) = tests {
            policy.commands.insert("tests".into(), argv);
            tasks.push(
                json!({"id":"tests","runtime":"check","command":"tests","depends_on":["change"]}),
            );
        }
        let plan: Plan = serde_json::from_value(json!({"tasks":tasks}))?;
        validate(&plan, &policy)?;
        Ok((plan, policy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_reviewed_list_of_text_files_and_local_ports() {
        let mut model = LocalModel {
            model: "small".into(),
            port: 1234,
            edit: vec!["prices.py".into()],
            context: vec!["check.py".into()],
        };
        let exe = std::env::current_exe().unwrap();
        let (plan, policy) = model
            .prepare(
                &exe,
                "fix the totals",
                true,
                Some(vec![exe.display().to_string()]),
                false,
            )
            .unwrap();
        assert_eq!(plan.tasks.len(), 3);
        assert_eq!(plan.tasks[1].access, Some(Access::Read));
        assert_eq!(plan.tasks[1].depends_on, plan.tasks[2].depends_on);
        assert!(policy.harnesses["review"].iter().any(|a| a == "--review"));
        assert!(!policy.harnesses["edit"].iter().any(|a| a == "--review"));
        for forbidden in ["Prices.py", "../outside", "--review", ".ssh/config"] {
            model.context = vec![forbidden.into()];
            assert!(model.validate(false).is_err());
        }
        model.context.clear();
        model.port = 0;
        assert!(model.validate(false).is_err());
    }
}
