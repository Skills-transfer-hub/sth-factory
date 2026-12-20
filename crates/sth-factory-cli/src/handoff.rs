//! Explicit handoff. No worktree writes, repository hooks, force updates or network operations.
use super::*;
use sha2::{Digest, Sha256};
use std::process::{Command, Stdio};
use sth_factory::diffscan;

#[derive(Args, Debug)]
pub struct Selection {
    #[command(flatten)]
    run: RunDir,
    /// Successful task whose cumulative change you reviewed.
    #[arg(long)]
    task: String,
    /// Require this exact patch digest. Obtain it with review or report.
    #[arg(long)]
    sha256: Option<String>,
    /// Explicitly recover a successful task from an otherwise failed run.
    #[arg(long)]
    allow_failed_run: bool,
}

#[derive(Args, Debug)]
pub struct Branch {
    #[command(flatten)]
    selection: Selection,
    /// Git root. HEAD must still be the recorded base.
    #[arg(long, default_value = ".")]
    repo: PathBuf,
    /// New local branch. Existing refs are never moved.
    #[arg(long)]
    name: String,
}

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn binary(text: &str) -> bool {
    text.lines()
        .any(|line| line == "GIT binary patch" || line.starts_with("Binary files "))
}

struct Transfer {
    bytes: Vec<u8>,
    base: String,
    receipt: Value,
}

impl Selection {
    fn load(&self) -> Result<Transfer> {
        let root = &self.run.run_dir;
        let summary = factory::verify_run(root)?;
        ensure!(
            summary.status == "succeeded" || self.allow_failed_run,
            "run did not succeed. Inspect the failed checks before explicitly choosing --allow-failed-run"
        );
        let result = summary.tasks.get(&self.task).context("unknown task")?;
        ensure!(
            result.status == "succeeded",
            "the selected task did not succeed"
        );
        let base = summary.base.context("missing base")?;
        let relative = Path::new("tasks").join(&self.task).join("changes.patch");
        let bytes = factory::read_evidence(root, &relative, 16 * 1024 * 1024)?;
        let hash = digest(&bytes);
        ensure!(
            Some(&hash) == result.patch_sha256.as_ref(),
            "patch changed since verification"
        );
        ensure!(!bytes.is_empty(), "no changes in that task");
        if let Some(expected) = &self.sha256 {
            ensure!(
                *expected == hash,
                "the selected patch does not match the reviewed SHA-256"
            );
        }
        let text =
            std::str::from_utf8(&bytes).context("use manual inspection for a non-UTF-8 patch")?;
        ensure!(!binary(text), "binary content requires manual inspection");
        ensure!(
            !diffscan::contains_secret(text),
            "potential credentials in the patch. Inspect them locally"
        );
        let risks = diffscan::sensitive_changes(text);
        let tests = diffscan::weakened_tests(text);
        let receipt = json!({"task":self.task,"base":base,"sha256":hash,"bytes":bytes.len(),"attention":risks,
            "test_warnings":tests,"run_status":summary.status,"source_unchanged":summary.source_unchanged});
        Ok(Transfer {
            bytes,
            base,
            receipt,
        })
    }
}

pub fn export(selection: Selection, output: &Path) -> Result<Value> {
    let mut transfer = selection.load()?;
    new_file(output, &transfer.bytes)?;
    transfer.receipt["output"] = json!(output);
    Ok(transfer.receipt)
}

/// These commands operate on an empty, private index. Feed the patch on
/// stdin and use the exact same bytes as for the digest comparison.
pub fn branch(options: Branch) -> Result<Value> {
    let selection = options.selection;
    ensure!(
        selection.sha256.is_some(),
        "local branch creation requires --sha256 from the review"
    );
    ensure!(
        !options.name.starts_with('-')
            && !options.name.eq_ignore_ascii_case("HEAD")
            && !options.name.starts_with("refs/")
            && !options.name.chars().any(|c| c.is_control()),
        "invalid short branch name"
    );
    let mut change = selection.load()?;
    let (repo, head) = project::git_root(&options.repo)?;
    ensure!(
        head == change.base,
        "HEAD differs from the original base. Review the new commit before retrying"
    );
    let dir = tempfile::tempdir()?;
    let index = sth_factory::git::path_arg(&dir.path().join("index"))?;
    let git = |args: &[&str], input: &[u8]| -> Result<String> {
        let mut cmd = Command::new("git");
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        let mut stdin = tempfile::tempfile()?;
        stdin.write_all(input)?;
        std::io::Seek::rewind(&mut stdin)?;
        let out = cmd
            .current_dir(&repo)
            .env("GIT_INDEX_FILE", &index)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_AUTHOR_NAME", "STH Factory")
            .env("GIT_COMMITTER_NAME", "STH Factory")
            .env("GIT_AUTHOR_EMAIL", "factory@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "factory@example.invalid")
            .args([
                "--no-replace-objects",
                "-c",
                "core.hooksPath=",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "gc.auto=0",
            ])
            .args(args)
            .stdin(Stdio::from(stdin))
            .output()?;
        ensure!(
            out.status.success(),
            "git {} failed: {}",
            args[0],
            clean(&String::from_utf8_lossy(&out.stderr))
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    let reference = format!("refs/heads/{}", options.name);
    git(&["check-ref-format", &reference], &[])?;
    git(&["read-tree", &change.base], &[])?;
    git(
        &["apply", "--cached", "--whitespace=nowarn", "-"],
        &change.bytes,
    )?;
    let tree = git(&["write-tree"], &[])?;
    let message = format!(
        "Apply reviewed Factory task {}\n\nSTH-Patch-SHA256: {}\n",
        selection.task,
        selection.sha256.unwrap()
    );
    let commit = git(
        &["commit-tree", &tree, "-p", &change.base],
        message.as_bytes(),
    )?;
    // The empty old value is the create-only precondition, even if a ref
    // appeared during this operation. HEAD and the user's index stay put.
    git(&["update-ref", "--no-deref", &reference, &commit, ""], &[])?;
    change.receipt["branch"] = json!(options.name);
    change.receipt["commit"] = json!(commit);
    change.receipt["pushed"] = json!(false);
    change.receipt["checked_out"] = json!(false);
    Ok(change.receipt)
}
