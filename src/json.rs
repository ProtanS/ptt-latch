//! The few string/JSON/lockfile helpers the LCU check needs (no JSON crate). Pure.

/// `"isTransmitEnabled":true` -> Some(true). Substring parse, tolerant of spaces.
pub fn find_bool(json: &str, key: &str) -> Option<bool> {
    let pat = format!("\"{}\"", key);
    let at = json.find(&pat)? + pat.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

/// A body that is one JSON string (`"InProgress"`) -> InProgress.
pub fn json_string(body: &str) -> Option<&str> {
    let t = body.trim().strip_prefix('"')?;
    let end = t.find('"')?;
    Some(&t[..end])
}

/// Lockfile `name:pid:port:password:protocol` -> (port, password).
pub fn parse_lockfile(s: &str) -> Option<(u16, String)> {
    let mut it = s.trim().split(':');
    let _name = it.next()?;
    let _pid = it.next()?;
    let port = it.next()?.parse().ok()?;
    let pw = it.next()?;
    if pw.is_empty() {
        return None;
    }
    Some((port, pw.to_string()))
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bools() {
        let j = r#"{"isMuted":false,"isTransmitEnabled": true,"status":"active"}"#;
        assert_eq!(find_bool(j, "isTransmitEnabled"), Some(true));
        assert_eq!(find_bool(j, "isMuted"), Some(false));
        assert_eq!(find_bool(j, "nope"), None);
        assert_eq!(find_bool(r#"{"isTransmitEnabled":"x"}"#, "isTransmitEnabled"), None);
    }

    #[test]
    fn strings() {
        assert_eq!(json_string("\"InProgress\"\n"), Some("InProgress"));
        assert_eq!(json_string("{\"a\":1}"), None);
    }

    #[test]
    fn lockfile() {
        assert_eq!(parse_lockfile("LeagueClient:1234:56789:abc-DEF_1:https\n"), Some((56789, "abc-DEF_1".into())));
        assert_eq!(parse_lockfile("a:b"), None);
        assert_eq!(parse_lockfile("a:1:x:pw:https"), None);
    }

    #[test]
    fn b64() {
        assert_eq!(base64(b"riot:pw"), "cmlvdDpwdw==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b""), "");
    }
}
