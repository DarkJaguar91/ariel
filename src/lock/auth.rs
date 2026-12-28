//! Password check through PAM. Blocking (pam_unix waits ~2 s after a wrong
//! password), so callers run it off the UI thread.

use pam_client::conv_mock::Conversation;
use pam_client::{Context, Flag};

/// The PAM service: the configured one, else `ariel` if the system has it
/// (the NixOS module will add it), else `login`.
pub fn service(configured: Option<&str>) -> String {
    if let Some(s) = configured {
        return s.to_owned();
    }
    if std::path::Path::new("/etc/pam.d/ariel").exists() {
        "ariel".into()
    } else {
        "login".into()
    }
}

pub fn authenticate(service: &str, user: &str, password: &str) -> Result<(), String> {
    let conv = Conversation::with_credentials(user, password);
    let mut ctx = Context::new(service, Some(user), conv).map_err(|e| format!("PAM: {e}"))?;
    ctx.authenticate(Flag::NONE).map_err(|_| "Wrong password".to_owned())?;
    // Expired or locked accounts.
    ctx.acct_mgmt(Flag::NONE).map_err(|e| format!("Account: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talks to the real PAM stack; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn wrong_password_is_rejected() {
        let user = std::env::var("USER").unwrap();
        assert_eq!(
            authenticate(&service(None), &user, "definitely not it"),
            Err("Wrong password".into())
        );
    }

    #[test]
    fn service_override() {
        assert_eq!(service(Some("custom")), "custom");
    }
}
