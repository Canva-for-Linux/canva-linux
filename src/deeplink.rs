//! Links that come back from the browser at the end of a sign-in.
use crate::CANVA_SCHEME;
use anyhow::{bail, Result};

/// Longer than any browser hands to a protocol handler, short of the kernel's limit for one argument (128 KiB).
const MAX_LEN: usize = 64 * 1024;

/// Checks a `canva://` link without interpreting or logging it.
///
/// The link is passed on unchanged: the application matches it against the sign-in it started, and any
/// change here would break that. Only what could not be a URL (RFC 3986) is refused.
pub fn check(link: &str) -> Result<&str> {
    let prefix = format!("{CANVA_SCHEME}://");
    match link.get(..prefix.len()) {
        Some(p) if p.eq_ignore_ascii_case(&prefix) => {}
        _ => bail!("not a {CANVA_SCHEME}:// link"),
    }
    if link.len() > MAX_LEN {
        bail!("the link is too long");
    }
    let bytes = link.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        let ok = match b {
            b'%' => bytes.get(i + 1..i + 3).is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)),
            _ => b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=".contains(&b),
        };
        if !ok {
            bail!("the link contains characters that a URL cannot have");
        }
    }
    let host = link[prefix.len()..].split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        bail!("the link names no action");
    }
    Ok(link)
}

/// What the link is for. Safe to log.
pub fn action(link: &str) -> &str {
    link.split_once("://").map_or("", |(_, r)| r.split(['/', '?', '#']).next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_links_are_unchanged() {
        for l in ["canva://sso-request?code=a%2Fb&state=x+y$'()", "CANVA://oauth-request/a?b=c#d"] {
            assert_eq!(check(l).unwrap(), l);
        }
        assert_eq!(action("canva://sso-request?code=1"), "sso-request");
    }

    #[test]
    fn invalid_links_are_refused() {
        let long = format!("canva://x?{}", "a".repeat(MAX_LEN));
        for l in [
            "https://canva.com",
            "canva:x",
            "canva://",
            "canva://?x",
            "canva://a b",
            "canva://a\n",
            "canva://a%2",
            "canva://a`id`",
            "canva://a\"b",
            "canva://é",
            "-a",
            "",
            long.as_str(),
        ] {
            assert!(check(l).is_err(), "{}", &l[..l.len().min(20)]);
        }
    }
}
