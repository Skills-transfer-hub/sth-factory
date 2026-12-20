//! Self-contained report and optional read-only single-run server.
use super::*;
use tiny_http::{Header, Method, Request, Response, Server};

fn policy(nonce: &str, live: bool) -> String {
    let connect = if live { "'self'" } else { "'none'" };
    format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src data:; connect-src {connect}; form-action 'none'; base-uri 'none'; object-src 'none'"
    )
}
fn page(data: &Value, live: bool) -> String {
    // All untrusted material is a single inert JSON island. Never interpolate
    // it into a script, CSS or template directive.
    let json = data
        .to_string()
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    include_str!("../web/index.html")
        .replace("{{CSP}}", &policy(&nonce, live))
        .replace("{{NONCE}}", &nonce)
        .replace("{{STYLE}}", include_str!("../web/style.css"))
        .replace("{{SCRIPT}}", include_str!("../web/report.js"))
        .replacen("{{DATA}}", &json, 1)
}
pub fn report(options: review::Options, output: &Path) -> Result<Value> {
    let data = review::snapshot(&options)?;
    let html = page(&data, false);
    new_file(output, html.as_bytes())?;
    Ok(
        json!({"report":std::path::absolute(output)?,"sha256":handoff::digest(html.as_bytes()),"verified":data["verified"],
        "run_status":data["status"],"attention":data["attention"],"metadata_only":options.metadata_only,"include_logs":options.include_logs}),
    )
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

fn route(
    request: &Request,
    host: &str,
    authorization: &str,
    shell: &str,
    options: &review::Options,
) -> (u16, &'static str, String) {
    let values = |key: &str| {
        request
            .headers()
            .iter()
            .filter(|header| header.field.as_str().as_str().eq_ignore_ascii_case(key))
            .map(|header| header.value.as_str())
            .collect::<Vec<_>>()
    };
    let origin = format!("http://{host}");
    if values("Host") != [host]
        || values("Origin").iter().any(|o| **o != origin)
        || values("Sec-Fetch-Site")
            .iter()
            .any(|s| !matches!(*s, "none" | "same-origin"))
    {
        return (403, "text/plain", "Forbidden".into());
    }
    if request.method() != &Method::Get {
        return (405, "text/plain", "GET only".into());
    }
    match request.url() {
        "/" => (200, "text/html", shell.to_owned()),
        "/snapshot" if values("Authorization") == [authorization] => {
            match review::snapshot(options) {
                Ok(data) => (200, "application/json", data.to_string()),
                Err(_) => (
                    409,
                    "application/json",
                    r#"{"error":"Evidence unavailable or changed. Run verify locally."}"#.into(),
                ),
            }
        }
        "/snapshot" => (401, "text/plain", "Access key required".into()),
        _ => (404, "text/plain", "Not found".into()),
    }
}

pub fn serve(options: review::Options, port: u16, json_mode: bool) -> Result<()> {
    factory::inspect_run(&options.run.run_dir)?;
    let server = Server::http(("127.0.0.1", port))
        .map_err(|e| anyhow::anyhow!("could not listen on loopback: {e}"))?;
    let host = server
        .server_addr()
        .to_ip()
        .context("unexpected listener")?
        .to_string();
    let key = uuid::Uuid::new_v4().simple().to_string();
    let authorization = format!("Bearer {key}");
    let shell = page(&Value::Null, true);
    let cancel = Arc::new(AtomicBool::new(false));
    install_interrupt(cancel.clone())?;
    let url = format!("http://{host}/#{key}");
    if json_mode {
        println!("{}", json!({"url":url,"read_only":true}));
    } else {
        println!(
            "STH Factory · read-only monitor\n{url}\nKeep this URL private. Ctrl-C stops the server."
        );
    }
    std::io::stdout().flush()?;
    while !cancel.load(Ordering::Relaxed) {
        let Some(request) = server.recv_timeout(Duration::from_millis(150))? else {
            continue;
        };
        let (code, kind, body) = route(&request, &host, &authorization, &shell, &options);
        let mut response = Response::from_string(body)
            .with_status_code(code)
            .with_header(header("Content-Type", &format!("{kind}; charset=utf-8")));
        for (name, value) in [
            ("Cache-Control", "no-store"),
            ("Referrer-Policy", "no-referrer"),
            ("Content-Security-Policy", "frame-ancestors 'none'"),
            ("X-Content-Type-Options", "nosniff"),
            ("Cross-Origin-Resource-Policy", "same-origin"),
            ("X-Frame-Options", "DENY"),
        ] {
            response.add_header(header(name, value));
        }
        let _ = request.respond(response);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_data_cannot_break_out() {
        let html = super::page(
            &serde_json::json!({"attack":"</script><img src=x>{{NONCE}}&"}),
            false,
        );
        assert!(html.contains("\\u003c/script\\u003e\\u003cimg src=x\\u003e{{NONCE}}\\u0026"));
        assert!(!html.contains("<img src=x>"));
        assert!(html.contains("connect-src 'none'"));
    }
}
