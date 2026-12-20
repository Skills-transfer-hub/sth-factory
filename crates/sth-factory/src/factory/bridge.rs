//! Explicit, local, read-only STH library inputs. The operator selects both
//! the executable and the exact IDs a plan is permitted to reference.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SthBridge {
    pub executable: PathBuf,
    pub allow: Vec<String>,
}

impl SthBridge {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.executable.is_absolute() && self.executable.is_file(),
            "STH bridge must be an existing absolute executable"
        );
        #[cfg(windows)]
        ensure!(
            self.executable
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
            "STH bridge must be a native executable"
        );
        ensure!(
            !self.allow.is_empty()
                && self.allow.len() <= 256
                && self.allow.iter().all(|id| valid_id(id)),
            "provide between 1 and 256 local STH asset IDs"
        );
        Ok(())
    }
}

fn responses(bytes: &[u8], ids: &[String]) -> Result<Value> {
    let frames = std::str::from_utf8(bytes)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    ensure!(
        frames.len() == ids.len() + 1,
        "unexpected STH response count"
    );
    for (i, frame) in frames.iter().enumerate() {
        ensure!(
            frame["jsonrpc"] == "2.0"
                && frame["id"] == i + 1
                && frame.get("error").is_none()
                && frame["result"].is_object(),
            "STH bridge refused request {}",
            i + 1
        );
    }
    let handshake = &frames[0]["result"];
    ensure!(
        handshake["protocol_version"] == 1
            && handshake["methods"]
                .as_array()
                .is_some_and(|methods| methods.iter().any(|m| m == "library.get")),
        "this STH bridge does not offer library.get over protocol v1"
    );
    let mut assets = Vec::new();
    for (id, frame) in ids.iter().zip(frames.iter().skip(1)) {
        let asset = &frame["result"];
        ensure!(
            asset["id"] == *id && asset["body"].is_string(),
            "STH returned an unexpected library item"
        );
        assets.push(json!({"id":id,"kind":asset["kind"],"title":asset["title"],"body":asset["body"],"tags":asset["tags"]}));
    }
    Ok(json!({"status":{"protocol_version":1},"assets":assets}))
}

impl ContextRun<'_> {
    pub(super) fn asset_context(
        &self,
        task: &Task,
        worktree: &Path,
        folder: &Path,
        deadline: Instant,
    ) -> Result<Value> {
        if task.assets.is_empty() {
            return Ok(Value::Null);
        }
        let bridge = self.policy.sth.as_ref().context("missing STH bridge")?;
        let mut frames = vec![
            json!({"jsonrpc":"2.0","id":1,"method":"handshake","params":{"protocol_version":1}}),
        ];
        for (i, id) in task.assets.iter().enumerate() {
            ensure!(bridge.allow.contains(id), "unauthorized STH asset");
            frames
                .push(json!({"jsonrpc":"2.0","id":i+2,"method":"library.get","params":{"id":id}}));
        }
        let mut input = vec![];
        for frame in frames {
            serde_json::to_writer(&mut input, &frame)?;
            input.push(b'\n');
        }
        let argv = [
            bridge.executable.as_os_str().to_owned(),
            "bridge".into(),
            "--stdio".into(),
        ];
        let (status, stdout, _) = self.process(&argv, worktree, &input, deadline, None, None)?;
        ensure!(status.success(), "STH bridge exited with {status}");
        let context = responses(&stdout, &task.assets)?;
        // Keep only identifiers and a receipt here. The runtime input itself
        // is private and is never part of a portable review report.
        write_json(
            &folder.join("sth.json"),
            &json!({"ids":task.assets,"sha256":digest(&serde_json::to_vec(&context)?)}),
        )?;
        Ok(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_library_results_only() {
        let hello = json!({"jsonrpc":"2.0","id":1,"result":{"protocol_version":1,"methods":["library.get"]}});
        let asset = json!({"jsonrpc":"2.0","id":2,"result":{"id":"rules","body":"read me","other":"private"}});
        let ids = vec!["rules".to_owned()];
        let data = format!("{hello}\n{asset}\n");
        let ctx = responses(data.as_bytes(), &ids).unwrap();
        assert_eq!(ctx["assets"][0]["body"], "read me");
        assert!(!ctx.to_string().contains("private"));
        for bad in [
            data.replace("rules", "wrong"),
            data.replace("library.get", "library.save"),
            data.replace("\"id\":2", "\"id\":9"),
            format!("{data}{asset}\n"),
        ] {
            assert!(responses(bad.as_bytes(), &ids).is_err());
        }
    }
}
