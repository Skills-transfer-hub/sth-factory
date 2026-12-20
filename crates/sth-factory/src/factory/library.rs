//! Pin selected local STH entries without copying the project library into Git.
//! Only the fields shown to a worker contribute to its versioned digest.
use super::*;

const FILE: &str = ".sth/local/code/library.json";
const MAX_DOCUMENT: u64 = 8 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    version: u8,
    items: Vec<Reference>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Reference {
    pub id: String,
    pub kind: String,
    pub title: String,
    body: String,
    #[serde(default, deserialize_with = "tags")]
    tags: Vec<String>,
}

fn tags<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}

impl Reference {
    pub fn from_item(value: &Value) -> Result<Self> {
        serde_json::from_value(value.clone()).map_err(|_| anyhow::anyhow!("invalid STH entry"))
    }

    pub fn sha256(&self) -> Result<String> {
        ensure!(
            valid_id(&self.id)
                && matches!(self.kind.as_str(), "prompt" | "artifact")
                && !self.title.trim().is_empty()
                && !self.body.trim().is_empty()
                && self.body.len() <= 1024 * 1024,
            "select a valid STH prompt or artifact up to 1 MiB"
        );
        ensure!(
            !std::iter::once(&self.title)
                .chain([&self.body])
                .chain(&self.tags)
                .any(|value| crate::diffscan::contains_secret(value)),
            "possible credentials in an STH reference"
        );
        Ok(digest(&serde_json::to_vec(self)?))
    }
}

/// Read the v1 project library as a regular file. The personal library and
/// Cloud are intentionally outside the scope of a local plan.
pub fn read(repo: &Path) -> Result<BTreeMap<String, Reference>> {
    let path = Path::new(FILE);
    if !repo.join(path).try_exists()? {
        return Ok(BTreeMap::new());
    }
    let bytes = read_evidence(repo, path, MAX_DOCUMENT)?;
    let document: Library = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("invalid STH library at {FILE}"))?;
    ensure!(
        document.version == 1 && document.items.len() <= 10_000,
        "expected STH project library v1, at most 10,000 entries"
    );
    let mut entries = BTreeMap::new();
    for item in document.items {
        ensure!(
            entries.insert(item.id.clone(), item).is_none(),
            "duplicate STH ID"
        );
    }
    Ok(entries)
}

/// Restrict the guided plan to the editor. Independent checks and reviewers
/// do not need the operator's private references.
pub fn attach(plan: &mut Plan, policy: &mut Policy, pins: BTreeMap<String, String>) -> Result<()> {
    ensure!(policy.sth.is_none(), "existing STH policy");
    let worker = plan
        .tasks
        .iter_mut()
        .find(|t| t.id == "change" && t.is_worker() && t.access != Some(Access::Read))
        .context("no change worker for STH references")?;
    ensure!(worker.assets.is_empty(), "existing STH selection");
    worker.assets = pins.keys().cloned().collect();
    policy.sth = Some(SthBridge::Project {
        project_items: pins,
    });
    validate(plan, policy)
}

pub fn pin(repo: &Path, ids: &[String]) -> Result<BTreeMap<String, String>> {
    let items = read(repo)?;
    let mut pins = BTreeMap::new();
    for id in ids {
        ensure!(valid_id(id), "invalid STH ID");
        let entry = items
            .get(id)
            .with_context(|| format!("no local STH item {id}"))?;
        ensure!(
            pins.insert(id.clone(), entry.sha256()?).is_none(),
            "duplicate STH ID"
        );
    }
    Ok(pins)
}

pub(super) fn selected(
    repo: &Path,
    pins: &BTreeMap<String, String>,
    ids: &[String],
) -> Result<Value> {
    let mut items = read(repo)?;
    let mut selected = Vec::new();
    for id in ids {
        let expected = pins.get(id).context("unauthorized STH reference")?;
        let entry = items
            .remove(id)
            .with_context(|| format!("missing STH entry {id}"))?;
        ensure!(
            entry.sha256()? == *expected,
            "STH entry {id} changed. Review it and prepare a new plan"
        );
        selected.push(entry);
    }
    Ok(json!({"status":{"protocol_version":1},"assets":selected}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_selected_content_is_pinned_and_shared() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join(FILE);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let save = |items: Value| {
            fs::write(&file, json!({"version":1,"items":items}).to_string()).unwrap()
        };
        let rule = json!({"id":"policy","title":"Review","body":"Keep integers","tags":null,
            "kind":"prompt","createdAt":"private","source":"project"});
        let other = json!({"id":"other","title":"Not shared","body":"private","kind":"artifact"});
        save(json!([rule, other]));
        let ids = vec!["policy".into()];
        let pins = pin(temp.path(), &ids).unwrap();
        assert_eq!(
            pins["policy"],
            Reference::from_item(&rule).unwrap().sha256().unwrap()
        );
        assert!(
            !selected(temp.path(), &pins, &ids)
                .unwrap()
                .to_string()
                .contains("private")
        );
        assert!(pin(temp.path(), &["policy".into(), "policy".into()]).is_err());
        assert!(selected(temp.path(), &pins, &["other".into()]).is_err());
        save(json!([rule, rule]));
        assert!(read(temp.path()).is_err());
        let mut edited = rule;
        edited["body"] = json!("Use floats");
        save(json!([edited]));
        assert!(selected(temp.path(), &pins, &ids).is_err());
        fs::write(&file, "{}").unwrap();
        assert!(read(temp.path()).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&file).unwrap();
            let outside = temp.path().join("other.json");
            fs::write(&outside, r#"{"version":1,"items":[]}"#).unwrap();
            std::os::unix::fs::symlink(outside, file).unwrap();
            assert!(read(temp.path()).is_err());
        }
    }
}
