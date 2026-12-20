use std::collections::BTreeMap;

struct Line<'a> {
    path: &'a str,
    number: usize,
    added: bool,
    text: &'a str,
}

fn file<'a>(name: &'a str, side: &str) -> &'a str {
    let name = name.trim_end().trim_matches('"');
    name.strip_prefix(side).unwrap_or(name)
}

fn lines(diff: &str) -> (Vec<Line<'_>>, Vec<&str>) {
    let (mut lines, mut deleted) = (Vec::new(), Vec::new());
    let (mut old, mut path, mut number, mut hunk) = ("", "", 0, false);
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            hunk = false;
        } else if let Some(name) = line.strip_prefix("--- ").filter(|_| !hunk) {
            old = file(name, "a/");
        } else if let Some(name) = line.strip_prefix("+++ ").filter(|_| !hunk) {
            path = file(name, "b/");
            if path == "/dev/null" {
                deleted.push(old);
            }
        } else if let Some(range) = line.strip_prefix("@@ ") {
            hunk = true;
            number = range
                .split(' ')
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|part| part.split(',').next()?.parse().ok())
                .unwrap_or(0);
        } else if hunk {
            match line.as_bytes().first() {
                Some(b'+') => {
                    lines.push(Line {
                        path,
                        number,
                        added: true,
                        text: &line[1..],
                    });
                    number += 1;
                }
                Some(b'-') => lines.push(Line {
                    path,
                    number,
                    added: false,
                    text: &line[1..],
                }),
                Some(b' ') | None => number += 1,
                _ => {}
            }
        }
    }
    (lines, deleted)
}

fn words<'a>(text: &'a str, needle: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    text.match_indices(needle)
        .filter(|(at, _)| !text[..*at].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
        .map(move |(at, _)| &text[at + needle.len()..])
}

fn secret(text: &str) -> Option<&'static str> {
    let run = |prefix: &str, extra: &str| {
        words(text, prefix)
            .map(|rest| {
                rest.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || extra.contains(*c))
                    .count()
            })
            .max()
            .unwrap_or(0)
    };
    let pem = || {
        text.split("-----BEGIN ").skip(1).any(|rest| {
            let label = rest.len()
                - rest
                    .trim_start_matches(|c: char| c.is_ascii_uppercase() || c == ' ')
                    .len();
            rest[..label].ends_with("PRIVATE KEY") && rest[label..].starts_with("-----")
        })
    };
    if ["sth_at_", "sth_rt_", "sth_pat_"]
        .iter()
        .any(|prefix| run(prefix, "_-") >= 12)
    {
        Some("STH token")
    } else if ["Bearer ", "bearer ", "BEARER "]
        .iter()
        .any(|prefix| run(prefix, "._-+/=") >= 16)
    {
        Some("bearer credential")
    } else if run("sk-ant-", "_-") >= 20 {
        Some("Anthropic key")
    } else if run("sk-proj-", "_-") >= 20 || run("sk-", "") >= 20 {
        Some("OpenAI key")
    } else if ["ghp_", "gho_", "ghs_", "ghu_", "ghr_"]
        .iter()
        .any(|prefix| run(prefix, "") >= 36)
        || run("github_pat_", "_") >= 40
    {
        Some("GitHub token")
    } else if run("AKIA", "") == 16 {
        Some("AWS key")
    } else if run("AccountKey=", "+/") >= 40 {
        Some("Azure storage key")
    } else if pem() {
        Some("private key")
    } else {
        None
    }
}

/// Conservative preflight for text that would leave the worker process.
pub fn contains_secret(text: &str) -> bool {
    text.lines().any(|line| secret(line).is_some())
}

pub fn secrets(diff: &str) -> Vec<String> {
    lines(diff)
        .0
        .iter()
        .filter(|line| line.added)
        .filter_map(|line| {
            Some(format!(
                "{}:{} ({})",
                line.path,
                line.number,
                secret(line.text)?
            ))
        })
        .collect()
}

const WEAKENINGS: &[(&[&str], &str)] = &[
    (&["#[ignore"], "test sauté (#[ignore])"),
    (
        &["#[allow(", "#![allow("],
        "avertissement désactivé (#[allow])",
    ),
    (
        &[
            "it.skip",
            "test.skip",
            "describe.skip",
            "it.todo",
            "test.todo",
            "describe.todo",
            "xtest(",
            "xdescribe(",
            "skip: true",
        ],
        "test sauté (skip)",
    ),
    (
        &[
            "it.only",
            "test.only",
            "describe.only",
            "fdescribe(",
            "only: true",
        ],
        "focus (.only) : les autres tests ne tournent plus",
    ),
    (
        &["@pytest.mark.skip", "@pytest.mark.xfail", "@unittest.skip"],
        "test sauté (pytest / unittest)",
    ),
    (
        &[
            "Skip =",
            "Skip=",
            "[Ignore",
            "[Explicit",
            "Assert.Inconclusive",
            "Assert.Ignore",
        ],
        "test sauté (.NET)",
    ),
    (
        &["#pragma warning disable"],
        "avertissement désactivé (#pragma)",
    ),
    (&["[ExcludeFromCodeCoverage"], "code exclu de la couverture"),
    (
        &["@ts-ignore", "@ts-expect-error", "@ts-nocheck"],
        "erreur de type masquée",
    ),
    (&["eslint-disable"], "règle de lint désactivée"),
];

fn test_file(path: &str) -> bool {
    let path = format!("/{}", path.to_ascii_lowercase());
    let name = path.rsplit('/').next().unwrap_or_default();
    [
        "/test/",
        "/tests/",
        "/__tests__/",
        "/spec/",
        "/specs/",
        ".test/",
        ".tests/",
    ]
    .iter()
    .any(|part| path.contains(part))
        || name.contains(".test.")
        || name.contains(".spec.")
        || ["test.cs", "tests.cs", "_test.py", "_test.go", "_test.rs"]
            .iter()
            .any(|end| name.ends_with(end))
        || name.starts_with("test_") && name.ends_with(".py")
}

fn assertions(text: &str) -> i64 {
    (words(text, "assert")
        .filter(|rest| !rest.starts_with(char::is_alphanumeric))
        .count()
        + words(text, "Assert.").count()
        + words(text, "expect(").count()
        + text.matches(".Should").count()) as i64
}

pub fn weakened_tests(diff: &str) -> Vec<String> {
    let (lines, deleted) = lines(diff);
    let mut found: Vec<String> = deleted
        .into_iter()
        .filter(|path| test_file(path))
        .map(|path| format!("{path} : fichier de test supprimé"))
        .collect();
    let mut balance = BTreeMap::new();
    for line in &lines {
        if test_file(line.path) {
            *balance.entry(line.path).or_insert(0) +=
                assertions(line.text) * if line.added { 1 } else { -1 };
        }
        if line.added
            && let Some((_, label)) = WEAKENINGS.iter().find(|(needles, _)| {
                needles
                    .iter()
                    .any(|needle| words(line.text, needle).next().is_some())
            })
        {
            found.push(format!("{}:{} : {label}", line.path, line.number));
        }
    }
    found.extend(
        balance
            .into_iter()
            .filter(|(_, net)| *net < 0)
            .map(|(path, net)| format!("{path} : {} assertion(s) de moins", -net)),
    );
    found
}

/// Language-independent hints for the person reviewing the patch. Match
/// changed lines and filenames, never unchanged hunk context. This is a
/// heuristic, deliberately independent of what a review worker says.
pub fn sensitive_changes(diff: &str) -> Vec<&'static str> {
    let mut found = std::collections::BTreeSet::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        let header = line.starts_with("diff --git ");
        if header {
            in_hunk = false;
        }
        if line.starts_with("@@ ") {
            in_hunk = true;
            continue;
        }
        if !header && !(in_hunk && line.starts_with(['+', '-'])) {
            continue;
        }
        let text = line.to_ascii_lowercase();
        if header {
            if [
                "/.github/workflows/",
                "/.gitlab-ci",
                "/dockerfile",
                "/compose.y",
                "/deploy/",
                "/.circleci/",
                "/jenkinsfile",
                ".tf ",
            ]
            .iter()
            .any(|key| text.contains(key))
            {
                found.insert("deployment");
            }
            if [
                "/cargo.toml",
                "/cargo.lock",
                "/package.json",
                "lock.json",
                "/yarn.lock",
                "lock.yaml",
                "/pyproject.toml",
                "/requirements",
                "/pipfile",
                "/uv.lock",
                "/go.mod",
                "/go.sum",
                "/pom.xml",
                ".csproj",
            ]
            .iter()
            .any(|key| text.contains(key))
            {
                found.insert("dependencies");
            }
            if text.contains(".sql ") {
                found.insert("database");
            }
        }
        if text.contains('€')
            || text.contains('£')
            || text
                .as_bytes()
                .windows(2)
                .any(|s| s[0] == b'$' && s[1].is_ascii_digit())
        {
            found.insert("money");
        }
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            match word {
                "price" | "prices" | "prix" | "tarif" | "amount" | "montant" | "money"
                | "cents" | "centimes" | "tax" | "taxes" | "vat" | "tva" | "billing"
                | "payment" | "payments" | "checkout" | "invoice" | "balance" | "refund"
                | "currency" | "stripe" | "eur" | "usd" => {
                    found.insert("money");
                }
                "auth" | "oauth" | "oauth2" | "login" | "jwt" | "password" | "passwd"
                | "secret" | "secrets" | "token" | "credentials" | "permission" | "permissions"
                | "authorize" | "acl" | "rbac" | "sudo" | "chmod" | "chown" => {
                    found.insert("access");
                }
                "email" | "address" | "phone" | "telephone" | "customers" | "customer" | "ssn"
                | "gdpr" | "rgpd" | "pii" => {
                    found.insert("personal_data");
                }
                "migration" | "migrations" | "alembic" | "flyway" => {
                    found.insert("database");
                }
                _ => {}
            }
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_both_sides_and_paths_but_never_unchanged_lines() {
        let diff = "diff --git a/.github/workflows/x.yml b/.github/workflows/x.yml\n@@ -1,2 +1,2 @@\n customer address\n-  cents = 89\n+  grant_permission()\ndiff --git a/Cargo.lock b/Cargo.lock\n";
        assert_eq!(
            sensitive_changes(diff),
            ["access", "dependencies", "deployment", "money"]
        );
        assert_eq!(
            sensitive_changes(
                "diff --git a/migrations/01.sql b/migrations/01.sql\n@@ -1 +1 @@\n+email"
            ),
            ["database", "personal_data"]
        );
        assert!(
            sensitive_changes(
                "diff --git a/centsize.md b/centsize.md\n@@ -1 +1 @@\n+Reroute the taxi"
            )
            .is_empty()
        );
    }

    fn patch(path: &str, removed: &[&str], added: &[&str]) -> String {
        let mut patch = format!(
            "diff --git a/{path} b/{path}\nindex 1..2 100644\n--- a/{path}\n+++ b/{path}\n@@ -3,{} +7,{} @@ fn context()\n context\n",
            removed.len() + 1,
            added.len() + 1
        );
        for line in removed {
            patch += &format!("-{line}\n");
        }
        for line in added {
            patch += &format!("+{line}\n");
        }
        patch
    }

    #[test]
    fn secrets_names_file_line_and_kind_without_the_value() {
        let fake = |prefix: &str, length: usize| format!("{prefix}{}", "a1B2".repeat(length / 4));
        for (line, kind) in [
            (
                format!("ANTHROPIC={}", fake("sk-ant-", 24)),
                "Anthropic key",
            ),
            (format!("key = \"{}\"", fake("sk-proj-", 24)), "OpenAI key"),
            (format!("key = \"{}\"", fake("sk-", 24)), "OpenAI key"),
            (format!("token: {}", fake("ghp_", 36)), "GitHub token"),
            (format!("STH={}", fake("sth_at_", 20)), "STH token"),
            (format!("STH={}", fake("sth_rt_", 20)), "STH token"),
            (
                format!("Authorization: {}", fake("Bearer ", 32)),
                "bearer credential",
            ),
            (
                format!("token: {}", fake("github_pat_", 40)),
                "GitHub token",
            ),
            (format!("id={}", fake("AKIA", 16)), "AWS key"),
            (
                format!("Endpoint=x;{}==", fake("AccountKey=", 40)),
                "Azure storage key",
            ),
            (
                format!("-----BEGIN {}-----", "OPENSSH PRIVATE KEY"),
                "private key",
            ),
        ] {
            let found = secrets(&patch("src/config.rs", &[], &["harmless", &line]));
            assert_eq!(found, [format!("src/config.rs:9 ({kind})")], "{line}");
        }
        for harmless in [
            "class=\"sk-fading-circle-animation-delay\"".to_owned(),
            format!("let risk-{} = 1;", "a".repeat(30)),
            format!("{} too short", fake("ghp_", 20)),
            format!("{}0 too long", fake("AKIA", 16)),
            "if text.contains(\"-----BEGIN \") && ends(\"PRIVATE KEY-----\") {".to_owned(),
        ] {
            assert!(
                secrets(&patch("a.rs", &[], &[&harmless])).is_empty(),
                "{harmless}"
            );
        }
        let removed = patch("a.rs", &[&fake("ghp_", 36)], &["clean"]);
        assert!(secrets(&removed).is_empty());
        let content = format!(
            "{}+++ b/{}\n",
            patch("a.rs", &[], &["first"]),
            fake("ghp_", 36)
        );
        assert_eq!(secrets(&content), ["a.rs:9 (GitHub token)"]);
    }

    #[test]
    fn weakened_tests_lists_skips_silenced_checks_and_lost_assertions() {
        let rust = patch(
            "crates/core/tests/billing.rs",
            &["    assert_eq!(total, 120);", "    assert!(paid);"],
            &["#[ignore]", "    assert!(total > 0);"],
        );
        assert_eq!(
            weakened_tests(&rust),
            [
                "crates/core/tests/billing.rs:8 : test sauté (#[ignore])",
                "crates/core/tests/billing.rs : 1 assertion(s) de moins"
            ]
        );
        let web = patch(
            "src/cart.test.ts",
            &[],
            &[
                "it.only('adds', () => {",
                "  // @ts-ignore",
                "  expect(total).toBe(3);",
                "  submit.skip(form);",
                "  process.exit(1);",
            ],
        );
        assert_eq!(
            weakened_tests(&web),
            [
                "src/cart.test.ts:8 : focus (.only) : les autres tests ne tournent plus",
                "src/cart.test.ts:9 : erreur de type masquée"
            ]
        );
        let source = patch(
            "src/lib.rs",
            &["    assert!(ready);"],
            &["#[allow(dead_code)]"],
        );
        assert_eq!(
            weakened_tests(&source),
            ["src/lib.rs:8 : avertissement désactivé (#[allow])"]
        );
        let deleted = "diff --git a/tests/old.py b/tests/old.py\ndeleted file mode 100644\n--- a/tests/old.py\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-def test_old():\n-    assert True\n";
        assert_eq!(
            weakened_tests(deleted),
            ["tests/old.py : fichier de test supprimé"]
        );
        let honest = patch(
            "tests/a_test.go",
            &["assert.Equal(t, 1, got)"],
            &["assert.Equal(t, 2, got)", "require := assertions(t)"],
        );
        assert!(weakened_tests(&honest).is_empty());
    }
}
