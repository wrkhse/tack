use tack_core::SecretName;

use crate::SinkError;

/// The Keychain service every tack secret is kept under. Its account is the
/// secret's name.
#[cfg(target_os = "macos")]
const SERVICE: &str = "tack";

/// `security`'s exit code for an item that is not there.
#[cfg(target_os = "macos")]
const NOT_FOUND: i32 = 44;

/// The value of the secret `name`, from the user's Keychain.
///
/// # Errors
///
/// `secret_missing` when Keychain holds none, and `secret_unreadable` when it
/// gives none. Neither holds any of the value.
#[cfg(target_os = "macos")]
pub fn value(name: &SecretName) -> Result<String, SinkError> {
    let name = name.as_str();
    let unreadable = |error: &dyn std::fmt::Display| {
        SinkError::new("secret_unreadable", format!("{name}: {error}"))
    };
    let out = std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", SERVICE, "-a", name, "-w"])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| unreadable(&error))?;
    if !out.status.success() && out.status.code() != Some(NOT_FOUND) {
        return Err(unreadable(&String::from_utf8_lossy(&out.stderr).trim()));
    }

    let value = String::from_utf8(out.stdout).map_err(|_| unreadable(&"not text"))?;
    let value = value.trim_end_matches('\n');
    if value.is_empty() {
        return Err(SinkError::new(
            "secret_missing",
            format!(
                "{name}: add it with security add-generic-password -U -s {SERVICE} -a {name} -w"
            ),
        ));
    }
    Ok(value.to_owned())
}

/// Secrets are read from macOS's Keychain alone so far.
///
/// # Errors
///
/// `secret_unavailable`.
#[cfg(not(target_os = "macos"))]
pub fn value(name: &SecretName) -> Result<String, SinkError> {
    Err(SinkError::new(
        "secret_unavailable",
        format!(
            "{}: secrets are read only from macOS Keychain so far",
            name.as_str()
        ),
    ))
}
