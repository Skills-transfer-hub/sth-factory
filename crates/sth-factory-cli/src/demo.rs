//! Fully offline onboarding. Only the two sample writers and the reviewer
//! are scripted. Planning, Git copies, retries, checks and export are real.
use super::*;
use std::io::Read;

const SAMPLE: &str = "STH Factory · shipping example\n";
const INITIAL: &str = "{\n  \"free_from_cents\": 8000,\n  \"fee_cents\": 450\n}\n";
const README: &str = "# Dispatch\n\nStandard shipping is free for orders of €80 or more.\n";

pub fn prepare(dest: &Path) -> Result<(Project, PathBuf)> {
    fresh_directory(dest)?;
    let dest = dest.canonicalize()?;
    let repo = dest.join("source");
    let config = dest.join("config");
    fresh_directory(&repo)?;
    fresh_directory(&config)?;
    let git = |args: &[&str]| -> Result<()> {
        let mut cmd = std::process::Command::new("git");
        cmd.current_dir(&repo)
            .args(["-c", "core.hooksPath=", "-c", "core.autocrlf=false"])
            .args(args);
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        let output = cmd
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_AUTHOR_NAME", "STH Factory")
            .env("GIT_COMMITTER_NAME", "STH Factory")
            .env("GIT_AUTHOR_EMAIL", "demo@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "demo@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-01-01T12:00:00+00:00")
            .env("GIT_COMMITTER_DATE", "2026-01-01T12:00:00+00:00")
            .output()
            .context("the demo needs Git")?;
        ensure!(
            output.status.success(),
            "demo Git setup failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    };
    git(&["init", "--quiet", "--initial-branch=main"])?;
    for (name, body) in [
        ("README.md", README),
        ("shipping.json", INITIAL),
        ("fixture.txt", SAMPLE),
    ] {
        new_file(&repo.join(name), body.as_bytes())?;
    }
    git(&["add", "--", "shipping.json", "README.md", "fixture.txt"])?;
    git(&["commit", "--quiet", "-m", "Seed shipping rules"])?;
    fs::write(
        repo.join("README.md"),
        format!("{README}\nUncommitted human note. Keep this line.\n"),
    )?;
    new_file(&repo.join("notes.txt"), b"Untracked human work\n")?;
    let me = std::env::current_exe()?
        .to_str()
        .context("executable path is not UTF-8")?
        .to_owned();
    let command = |mode: &str| json!([me, "sample-worker", mode]);
    let policy = json!({
        "commands":{"prices":command("test"),"accept":command("accept")},
        "harnesses":{"editor":command("edit"),"docs":command("docs"),"reviewer":command("review")},
        "workers":2,"max_attempts":2,"task_timeout":30,"run_timeout":120
    });
    let plan = json!({"tasks":[
        {"id":"shipping","runtime":"harness","access":"edit","command":"editor","prompt":"Lower the free shipping threshold to €50. Preserve the existing fee."},
        {"id":"guide","runtime":"harness","access":"edit","command":"docs","prompt":"Document the new threshold in the customer guide."},
        {"id":"boundaries","runtime":"check","command":"prices","depends_on":["shipping"]},
        {"id":"review","runtime":"harness","access":"read","command":"reviewer","depends_on":["guide"],"prompt":"Check the customer guide and flag any price changes for human attention."},
        {"id":"acceptance","runtime":"check","command":"accept","depends_on":["boundaries","review"]}
    ]});
    save_json(&config.join("plan.json"), &plan)?;
    save_json(&config.join("policy.json"), &policy)?;
    Ok((Project { repo, config }, dest.join("run")))
}

pub fn worker(mode: &str) -> Result<()> {
    let mut request = Vec::new();
    std::io::stdin().take(262_144).read_to_end(&mut request)?;
    let envelope: Value = serde_json::from_slice(&request)?;
    ensure!(
        envelope["protocol_version"] == 1 && fs::read_to_string("fixture.txt")? == SAMPLE,
        "demo fixture required"
    );
    let task = &envelope["task"];
    let replace = |name: &str, old: &str, new: &str| -> Result<()> {
        ensure!(
            fs::symlink_metadata(name)?.is_file() && fs::read_to_string(name)? == old,
            "unexpected sample content"
        );
        let mut temp = tempfile::NamedTempFile::new_in(".")?;
        temp.write_all(new.as_bytes())?;
        temp.persist(name)?;
        Ok(())
    };
    match mode {
        "edit" => {
            // Deliberately miss the inclusive boundary once, so the first
            // failing check and the independent repair are visible on disk.
            let fixed = task["feedback"]
                .as_str()
                .is_some_and(|s| s.contains("5000 cents must qualify"));
            let limit = if fixed { "5000" } else { "5001" };
            replace("shipping.json", INITIAL, &INITIAL.replace("8000", limit))?;
            println!(
                "Sample editor · set the threshold to {limit} cents. The shipping fee is unchanged."
            );
        }
        "docs" => {
            replace("README.md", README, &README.replace("€80", "€50"))?;
            println!("Sample writer · updated the published threshold in README.md.");
        }
        "review" => {
            let guide = fs::read_to_string("README.md")?;
            ensure!(guide == README.replace("€80", "€50"), "guide mismatch");
            println!(
                "VERDICT: PASS\nESCALATE: YES\n\nThe guide includes the new threshold and makes the boundary inclusive. A person should confirm the price change."
            );
        }
        "test" | "accept" => {
            let rules: Value = serde_json::from_slice(&fs::read("shipping.json")?)?;
            let limit = rules["free_from_cents"]
                .as_i64()
                .context("missing threshold")?;
            let fee = rules["fee_cents"].as_i64().context("missing fee")?;
            for (price, expected) in [(0, 450), (4999, 450), (5000, 0), (5001, 0), (8000, 0)] {
                let actual = if price >= limit { 0 } else { fee };
                ensure!(
                    actual == expected,
                    "{price} cents must qualify for a {expected} cent fee, observed {actual}"
                );
                println!("PASS  order {price:>4} cents  →  shipping {actual} cents");
            }
            if mode == "accept" {
                let guide = fs::read_to_string("README.md")?;
                ensure!(
                    guide.contains(&format!("€{} or more", limit / 100)),
                    "customer guide and rules disagree"
                );
                println!("PASS  customer guide matches the tested rule");
            }
        }
        _ => anyhow::bail!("unknown sample operation"),
    }
    Ok(())
}
