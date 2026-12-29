//! Fetching from the web, with curl: rare enough that an HTTP and TLS
//! library isn't worth its size.

use std::process::Stdio;

const TIMEOUT: &str = "10";

/// The body at `url`, at most `max` bytes. `query` is encoded and added.
pub async fn get(url: &str, query: &[(&str, &str)], max: usize) -> Result<Vec<u8>, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("not a web address".into());
    }
    let mut curl = tokio::process::Command::new("curl");
    curl.args(["--silent", "--show-error", "--fail", "--location"])
        .args(["--max-time", TIMEOUT])
        // Redirects can't lead to file:// and the like.
        .args(["--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--max-filesize", &max.to_string()]);
    if !query.is_empty() {
        curl.arg("--get");
    }
    for (name, value) in query {
        curl.args(["--data-urlencode", &format!("{name}={value}")]);
    }
    let out = curl
        .args(["--", url])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    if out.stdout.len() > max {
        return Err("too big".into());
    }
    Ok(out.stdout)
}
