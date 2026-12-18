//! Model authentication & OS keychain storage:
//! - Continue with ChatGPT (OpenAI local open-source loopback PKCE + Responses API)
//! - Sign in with OpenRouter (PKCE key minting + manual key paste)

pub mod chatgpt;
pub mod keychain;
pub mod openrouter;
pub mod responses;

use crate::error::{Error, Result};
use base64::Engine as _;
use sha2::{Digest, Sha256};

/// Generate a URL-safe random token (`bytes` of CSPRNG entropy).
pub(crate) fn random_b64url(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| Error::new(format!("CSPRNG failed: {e}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

/// Generate a v4 UUID string for `ext_agent_host_id`.
pub(crate) fn random_uuid_v4() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Error::new(format!("CSPRNG failed: {e}")))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

/// Compute S256 PKCE code challenge from a verifier.
pub(crate) fn pkce_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

/// Open a URL in the user's default system browser without stealing focus
/// inside Haste's runtime.
pub fn open_browser(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        let mut cmd = std::process::Command::new("rundll32");
        cmd.args(["url.dll,FileProtocolHandler", url]);
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
        cmd.spawn()
            .map_err(|e| Error::new(format!("could not open browser: {e}")))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| Error::new(format!("could not open browser: {e}")))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| Error::new(format!("could not open browser: {e}")))?;
        Ok(())
    }
}

/// Minimal one-shot HTTP loopback callback reader used by both OAuth flows.
/// Parses the request line (`GET /path?a=b&c=d HTTP/1.1`), writes a clean HTML
/// completion page, and returns the query parameters.
pub(crate) async fn wait_loopback_callback(
    listener: tokio::net::TcpListener,
    expected_path: &str,
    timeout: std::time::Duration,
) -> Result<std::collections::HashMap<String, String>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        if rem.is_zero() {
            return Err(Error::with_fix(
                "sign-in timed out waiting for the browser callback",
                "complete sign-in in the browser tab or try again",
            ));
        }
        let (mut stream, _) = tokio::time::timeout(rem, listener.accept())
            .await
            .map_err(|_| Error::new("sign-in timed out"))?
            .map_err(|e| Error::new(format!("loopback accept failed: {e}")))?;

        let mut buf = vec![0u8; 8192];
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| Error::new(format!("loopback read failed: {e}")))?;
        let req = String::from_utf8_lossy(&buf[..n]);
        let first_line = req.lines().next().unwrap_or("");
        let target = first_line.split_whitespace().nth(1).unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));

        if path != expected_path {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        }

        let params: std::collections::HashMap<String, String> =
            url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect();

        // The app still has to verify state and exchange the code. Never echo
        // provider parameters or claim the account is connected here.
        let (heading, message) = if params.contains_key("error")
            || !params.get("code").is_some_and(|code| !code.is_empty())
        {
            ("Sign-in didn’t finish", "Close this tab and try signing in again from Haste.")
        } else {
            ("Return to Haste", "You can close this tab. Check Haste to see whether your account connected.")
        };
        let icon = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../../../../assets/app-icon/shell-64.png"));
        let html = include_str!("return.html")
            .replace("{heading}", heading)
            .replace("{message}", message)
            .replace("{icon}", &icon);
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.flush().await;
        return Ok(params);
    }
}

#[cfg(test)]
#[tokio::test]
async fn callback_page_distinguishes_denial_without_exposing_provider_data() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use std::time::Duration;

    for (query, heading) in [
        ("code=private", "Return to Haste"),
        ("error=private", "Sign-in didn’t finish"),
        ("state=private", "Sign-in didn’t finish"),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let callback = wait_loopback_callback(listener, "/return", Duration::from_secs(3));
        let request = async {
            let mut client = TcpStream::connect(addr).await.unwrap();
            client.write_all(format!("GET /return?{query} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).await.unwrap();
            response
        };
        let (params, response) = tokio::join!(callback, request);
        assert!(params.unwrap().values().any(|v| v == "private"));
        assert!(response.contains(heading));
        assert!(!response.contains("private"));
    }
}
