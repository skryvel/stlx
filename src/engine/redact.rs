//! Secret redaction, applied at capture.
//!
//! Snapshots exist to be pasted into bug reports, so the stored file must be
//! safe with no post-processing (spec §8). Matching is on KEY NAMES, never on
//! value shape — entropy scanning is out of scope.

use crate::snapshot::Snapshot;

/// Substrings that mark a key as secret-bearing. Matched case-insensitively
/// against the key name.
///
/// `pass` covers password, passwd, passphrase. `gpg`/`gnupg` and `wallet`
/// cover agent and keyring plumbing.
const SECRET_MARKERS: &[&str] = &[
    "key", "token", "secret", "pass", "auth", "gpg", "gnupg", "wallet", "keyring",
    "credential",
];

/// Keys that match a marker but hold a PATH, not a credential.
///
/// `XAUTHORITY` points at the file containing the X cookie; the path is not
/// the cookie. It is also genuinely diagnostic for display problems, which is
/// a large part of what this tool is for, so redacting it would make the
/// report worse without making it safer. Same for the ICE and SSH agent
/// sockets.
///
/// This list is deliberately tiny and each entry is justified individually. It
/// is not a general escape hatch.
const PATH_NOT_SECRET: &[&str] = &["XAUTHORITY", "ICEAUTHORITY", "SSH_AUTH_SOCK"];

/// Not secrets, but personal identifiers — and §8's stated purpose is that the
/// snapshot be safe to paste with no post-processing. A Steam account name in
/// a public bug report is exactly what that promise should cover.
///
/// `USER`/`LOGNAME` are deliberately NOT here: they appear inside dozens of
/// paths (`/home/<user>/…`) that the report needs, so redacting them would
/// shred the output while the name stayed visible anyway.
const IDENTITY_KEYS: &[&str] = &["SteamUser", "SteamAppUser"];

pub const PLACEHOLDER: &str = "REDACTED";

pub fn is_secret_key(key: &str) -> bool {
    if PATH_NOT_SECRET.contains(&key) {
        return false;
    }
    if IDENTITY_KEYS.contains(&key) {
        return true;
    }
    let lower = key.to_ascii_lowercase();
    SECRET_MARKERS.iter().any(|m| lower.contains(m))
}

/// Redact in place. Runs LAST, after commands exist, because a secret set in
/// launch options appears in the command strings as well as the environment —
/// and the Commands section is the one built to be copy-pasted.
pub fn apply(snap: &mut Snapshot) {
    let mut secrets: Vec<String> = Vec::new();

    for var in &mut snap.env {
        if is_secret_key(&var.key) && !var.value.is_empty() {
            secrets.push(std::mem::take(&mut var.value));
            var.value = PLACEHOLDER.to_string();
            var.redacted = true;
        }
    }

    if secrets.is_empty() {
        return;
    }

    let scrub = |s: &mut String| {
        for secret in &secrets {
            if s.contains(secret.as_str()) {
                *s = s.replace(secret.as_str(), PLACEHOLDER);
            }
        }
    };

    for arg in &mut snap.commands.original {
        scrub(arg);
    }
    for cmd in [&mut snap.commands.straight_proton, &mut snap.commands.shell_into_prefix]
        .into_iter()
        .flatten()
    {
        scrub(cmd);
    }
    for fs in &mut snap.filesystems {
        scrub(&mut fs.path);
        scrub(&mut fs.mount_point);
    }
    for link in &mut snap.chain {
        scrub(&mut link.path);
        for arg in &mut link.args {
            scrub(arg);
        }
    }
    for err in &mut snap.errors {
        scrub(&mut err.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_obvious_markers() {
        for k in ["SGDBAPIKEY", "GITHUB_TOKEN", "MY_PASSWORD", "passwd", "GPG_TTY",
                  "KWALLET_SOCKET", "aws_secret", "gnupghome", "CREDENTIALS"] {
            assert!(is_secret_key(k), "{k} should be treated as secret-bearing");
        }
    }

    #[test]
    fn path_valued_authority_variables_are_not_secrets() {
        // The path is not the credential, and XAUTHORITY is diagnostic.
        for k in ["XAUTHORITY", "ICEAUTHORITY", "SSH_AUTH_SOCK"] {
            assert!(!is_secret_key(k), "{k} is a path, not a secret");
        }
    }

    #[test]
    fn ordinary_variables_are_untouched() {
        for k in ["PATH", "HOME", "STEAM_COMPAT_DATA_PATH", "LANG", "DISPLAY"] {
            assert!(!is_secret_key(k));
        }
    }
}
