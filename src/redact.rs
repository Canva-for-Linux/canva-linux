//! Removes credentials from text before it is stored or shown.
use regex::{Captures, Regex};
use std::sync::LazyLock;

const MASK: &str = "[redacted]";

static URL: LazyLock<Regex> = LazyLock::new(|| {
    // Everything after the path of a URL can carry an authorization code; so can userinfo.
    Regex::new(r#"(?i)\b([a-z][a-z0-9+.-]*)://(?:[^\s/?#"'<>@]*@)?([^\s?#"'<>]*)([?#][^\s"'<>]*)?"#).unwrap()
});
static HEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b((?:set-)?cookie|(?:proxy-)?authorization|x-csrf-token)(\s*[:=]\s*).+").unwrap());
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(["']?[a-z0-9_.-]*(?:passw(?:or)?d|passphrase|secret|token|session[_-]?id|auth[_-]?code|otp|credential|api[_-]?key|cookie|refresh|csrf|jwt|assertion)[a-z0-9_-]*["']?\s*(?:=|:|=>)\s*)("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\s,;&}\]]+)"#,
    )
    .unwrap()
});
static BEARER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(bearer|basic)\s+[a-z0-9._~+/=-]{8,}").unwrap());
static JWT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}(?:\.[A-Za-z0-9_-]*)?").unwrap());
static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}").unwrap());

pub fn redact(text: &str) -> String {
    let s = HEADER.replace_all(text, |c: &Captures| format!("{}{}{MASK}", &c[1], &c[2]));
    let s = URL.replace_all(&s, |c: &Captures| {
        // The path of an application link is as sensitive as its query.
        let web = matches!(c[1].to_ascii_lowercase().as_str(), "http" | "https" | "file" | "ws" | "wss");
        let rest = &c[2];
        let shown = if web { rest } else { rest.split('/').next().unwrap_or("") };
        let hidden = c.get(3).is_some() || shown.len() != rest.len();
        format!("{}://{shown}{}", &c[1], if hidden { MASK } else { "" })
    });
    let s = PAIR.replace_all(&s, |c: &Captures| format!("{}{MASK}", &c[1]));
    let s = BEARER.replace_all(&s, |c: &Captures| format!("{} {MASK}", &c[1]));
    let s = JWT.replace_all(&s, MASK);
    let s = EMAIL.replace_all(&s, MASK);
    match std::env::var("HOME") {
        Ok(home) if home.len() > 1 => s.replace(&home, "~"),
        _ => s.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_removed() {
        for line in [
            "open canva://sso-request/S3CRET?code=S3CRET&state=x",
            "GET https://www.canva.com/login?token=S3CRET#S3CRET",
            "GET https://user:S3CRET@example.com/x",
            "Set-Cookie: CAZ=S3CRET; Secure; HttpOnly",
            "Authorization: Bearer S3CRETS3CRET",
            "authorization=Bearer S3CRETS3CRET",
            r#"{"password": "S3CRET with spaces", "ok": 1}"#,
            r#"{"access_token":"S3CRET\"S3CRET"}"#,
            "refreshToken=S3CRET;",
            "sessionId: S3CRET",
            "bearer S3CRETS3CRET",
            "S3CRET@example.com signed in",
        ] {
            let out = redact(line);
            assert!(!out.contains("S3CRET"), "{line} -> {out}");
        }
        assert!(!redact("x eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl y").contains("eyJ"));
    }

    #[test]
    fn useful_text_survives() {
        let l = "dyld: Symbol not found: _TickCount Referenced from: /Applications/Canva.app/Contents/MacOS/Canva";
        assert_eq!(redact(l), l);
        assert_eq!(redact("GET https://www.canva.com/login"), "GET https://www.canva.com/login");
        assert_eq!(redact("open canva://sso-request?code=1"), format!("open canva://sso-request{MASK}"));
    }
}
