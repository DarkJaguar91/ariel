//! Password check through PAM. Blocking (pam_unix waits ~2 s after a wrong
//! password), so callers run it off the UI thread.

use pam_client::conv_mock::Conversation;
use pam_client::{Context, ErrorCode, Flag};
use std::ffi::CStr;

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

/// The user this process runs as, from the password database. Not `$USER`:
/// an environment without it would give PAM an empty name, and no password
/// could ever unlock the screen.
pub fn current_user() -> Option<String> {
    let mut buf = vec![0u8; 4096];
    // SAFETY: an all-zero passwd is a valid value for getpwuid_r to fill.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call, and `buf.len()` is the
    // buffer's real size. getpwuid_r (unlike getpwuid) is thread-safe.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
        return None;
    }
    // SAFETY: on success pw_name points to a NUL-terminated string in `buf`,
    // which is still alive.
    let name = unsafe { CStr::from_ptr(pwd.pw_name) };
    Some(name.to_string_lossy().into_owned()).filter(|n| !n.is_empty())
}

/// `Ok` if `password` is right and the account may log in. The error is
/// written for the lock screen to show.
pub fn authenticate(service: &str, user: &str, password: &str) -> Result<(), String> {
    let conv = Conversation::with_credentials(user, password);
    let mut ctx = Context::new(service, Some(user), conv).map_err(|e| format!("PAM ({service}): {e}"))?;
    if let Err(e) = ctx.authenticate(Flag::NONE) {
        eprintln!("ariel lock: PAM authenticate ({service}): {e}");
        // Modules explain some refusals themselves, e.g. pam_faillock's
        // "The account is locked due to 3 failed logins". That beats a
        // generic "wrong password".
        if let Some(said) = ctx.conversation().errors().last() {
            return Err(said.to_string_lossy().into_owned());
        }
        return Err(match e.code() {
            ErrorCode::AUTH_ERR => "Wrong password".to_owned(),
            ErrorCode::MAXTRIES => "Too many attempts; try again later".to_owned(),
            ErrorCode::USER_UNKNOWN => format!("PAM doesn't know the user {user:?}"),
            ErrorCode::AUTHINFO_UNAVAIL => "Can't check passwords right now".to_owned(),
            _ => format!("PAM: {e}"),
        });
    }
    match ctx.acct_mgmt(Flag::NONE) {
        // The password was right; an expired one shouldn't keep you out of
        // your own session.
        Ok(()) => Ok(()),
        Err(e) if e.code() == ErrorCode::NEW_AUTHTOK_REQD => Ok(()),
        Err(e) => {
            eprintln!("ariel lock: PAM account ({service}): {e}");
            Err(match e.code() {
                ErrorCode::ACCT_EXPIRED => "This account has expired".to_owned(),
                _ => format!("Account: {e}"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talks to the real PAM stack; run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the real PAM stack"]
    fn wrong_password_is_rejected() {
        let user = current_user().unwrap();
        assert_eq!(
            authenticate(&service(None), &user, "definitely not it"),
            Err("Wrong password".into())
        );
    }

    #[test]
    fn service_override() {
        assert_eq!(service(Some("custom")), "custom");
    }

    #[test]
    fn knows_who_we_are() {
        assert!(current_user().is_some_and(|u| !u.is_empty()));
    }
}
