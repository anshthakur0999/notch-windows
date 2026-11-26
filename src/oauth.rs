//! The small pieces of Google's sign-in for installed apps (OAuth with PKCE, RFC 7636): random
//! values, SHA-256, base64url, the sign-in address, reading the browser's answer, the pages shown
//! in the browser at the end, and Windows' per-user protection (DPAPI) for the saved sign-in.

use windows::Win32::Foundation::HLOCAL;
use windows::Win32::Security::Cryptography::*;
use windows::core::PCWSTR;

pub const CLIENT_ID: &str = "997260335171-9mtjm6507fnmm4en23elvsb0e90p94h0.apps.googleusercontent.com";
/// Google's "Desktop app" clients come with a secret that Google itself does not treat as secret, but
/// it is still kept out of the repository: it is read from the build environment.
pub const CLIENT_SECRET: Option<&str> = option_env!("NOTCH_GOOGLE_SECRET");
/// View-only access to events, plus who is signed in (name and email, for the account screen).
pub const SCOPE: &str = "openid email profile https://www.googleapis.com/auth/calendar.events.readonly";

pub fn random(n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok().then_some(b)
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok().then_some(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64url(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    s
}

pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for ch in s.trim_end_matches('=').bytes() {
        acc = acc << 6 | B64.iter().position(|&b| b == ch)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The PKCE challenge for a verifier: base64url(SHA-256(verifier)).
pub fn challenge(verifier: &str) -> Option<String> {
    sha256(verifier.as_bytes()).map(|h| b64url(&h))
}

/// Percent-encodes everything but the unreserved characters.
pub fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() + 1 && b.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a=1&b=two` as pairs, decoded.
pub fn form(q: &str) -> Vec<(String, String)> {
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (pct_decode(k), pct_decode(v))).collect()
}

/// The address the browser is sent to.
pub fn auth_url(port: u16, challenge: &str, state: &str) -> String {
    let redirect = format!("http://127.0.0.1:{port}");
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={challenge}&code_challenge_method=S256&state={state}&access_type=offline&prompt=consent",
        pct(CLIENT_ID),
        pct(&redirect),
        pct(SCOPE)
    )
}

/// What the browser's request to our local listener says.
#[derive(Debug, PartialEq)]
pub enum Redirect {
    Code(String),
    /// Google's `error` value, such as `access_denied`.
    Error(String),
    /// Not the answer (a favicon request, a wrong `state`, someone else poking the port).
    Other,
}

/// Reads the request line (`GET /?code=...&state=... HTTP/1.1`). Only an answer carrying our own
/// `state` counts.
pub fn parse_request(line: &str, state: &str) -> Redirect {
    let Some(query) = line.split(' ').nth(1).and_then(|t| t.strip_prefix("/?")) else { return Redirect::Other };
    let pairs = form(query);
    let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    if get("state").as_deref() != Some(state) {
        return Redirect::Other;
    }
    match (get("code"), get("error")) {
        (Some(c), _) if !c.is_empty() => Redirect::Code(c),
        (_, Some(e)) => Redirect::Error(e),
        _ => Redirect::Other,
    }
}

/// (name, email) from the id token Google returns with the tokens. The token came straight from
/// Google over TLS, so its signature is not checked: it is only used to show who signed in.
pub fn id_claims(id_token: &str) -> (String, String) {
    let claims = id_token.split('.').nth(1).and_then(b64url_decode).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let text = |k: &str| claims.as_ref().and_then(|c| c.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = match text("given_name") {
        n if n.is_empty() => text("name"),
        n => n,
    };
    (name, text("email"))
}

/// How sign-in ended, for the page shown in the browser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Connected,
    /// The user chose Deny.
    Denied,
    /// Google answered, but Notch could not finish (a rejected code, a missing secret, a full disk).
    Failed,
}

/// The whole HTTP answer shown in the browser when sign-in is over.
pub fn page(outcome: Outcome) -> String {
    let (icon, tint, title, line) = match outcome {
        Outcome::Connected => ("&#10003;", "#e3f2c1", "Notch is connected", "You can close this tab and go back to Notch."),
        Outcome::Denied => ("&#10005;", "#fbdcd6", "Access wasn't allowed", "Nothing was shared with Notch. You can close this tab."),
        Outcome::Failed => ("&#33;", "#fbdcd6", "Notch couldn't finish signing in", "Go back to Notch for what happened. You can close this tab."),
    };
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Notch</title><body style=\"margin:0;height:100vh;display:grid;place-items:center;background:#eceef1;font-family:Segoe UI,sans-serif;color:#14171c\"><div style=\"background:#fff;border-radius:16px;padding:36px 44px;text-align:center;box-shadow:0 2px 12px #0002\"><div style=\"width:44px;height:44px;line-height:44px;border-radius:50%;background:{tint};margin:0 auto 14px;font-size:20px\">{icon}</div><h1 style=\"font-size:20px;margin:0 0 6px\">{title}</h1><p style=\"margin:0;color:#5e6571;font-size:14px\">{line}</p></div>"
    );
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// Encrypts `data` so only this Windows user can read it back.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    blob(data, true)
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    blob(data, false)
}

fn blob(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if encrypt {
            CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pkce_challenge_matches_the_rfc_7636_example() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn base64url_round_trips_every_length_and_uses_the_url_alphabet() {
        for n in 0..40u8 {
            let data: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(250)).collect();
            let s = b64url(&data);
            assert!(!s.contains(['+', '/', '=']), "{s}");
            assert_eq!(b64url_decode(&s).unwrap(), data, "length {n}");
        }
        assert_eq!(b64url(&[0xFB, 0xFF]), "-_8");
        assert_eq!(b64url_decode("not base64!"), None);
    }

    #[test]
    fn random_values_differ_and_have_the_asked_length() {
        let (a, b) = (random(32).unwrap(), random(32).unwrap());
        assert_eq!((a.len(), b.len()), (32, 32));
        assert_ne!(a, b);
    }

    #[test]
    fn percent_encoding_keeps_unreserved_characters_and_decodes_back() {
        assert_eq!(pct("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(pct("http://127.0.0.1:5"), "http%3A%2F%2F127.0.0.1%3A5");
        assert_eq!(pct("openid email"), "openid%20email");
        assert_eq!(pct_decode("a%20b+c%2Fd%zz%2"), "a b c/d%zz%2");
        assert_eq!(pct_decode(&pct("naïve café & 100%")), "naïve café & 100%");
    }

    #[test]
    fn only_an_answer_with_our_state_counts() {
        let ok = "GET /?code=4%2F0AbC&scope=x&state=S1 HTTP/1.1";
        assert_eq!(parse_request(ok, "S1"), Redirect::Code("4/0AbC".into()));
        assert_eq!(parse_request(ok, "S2"), Redirect::Other, "a wrong state is ignored");
        assert_eq!(parse_request("GET /?error=access_denied&state=S1 HTTP/1.1", "S1"), Redirect::Error("access_denied".into()));
        assert_eq!(parse_request("GET /?code=x HTTP/1.1", "S1"), Redirect::Other, "no state");
        assert_eq!(parse_request("GET /favicon.ico HTTP/1.1", "S1"), Redirect::Other);
        assert_eq!(parse_request("garbage", "S1"), Redirect::Other);
        assert_eq!(parse_request("GET /?state=S1 HTTP/1.1", "S1"), Redirect::Other, "neither a code nor an error");
    }

    #[test]
    fn the_sign_in_address_asks_for_view_only_access_and_a_refresh_token() {
        let u = auth_url(5123, "CHAL", "ST");
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        for want in ["response_type=code", "code_challenge=CHAL", "code_challenge_method=S256", "state=ST", "access_type=offline", "redirect_uri=http%3A%2F%2F127.0.0.1%3A5123", "calendar.events.readonly"] {
            assert!(u.contains(want), "{want} in {u}");
        }
        assert!(!u.contains("auth%2Fcalendar&") && !u.contains("auth%2Fcalendar%20"), "no wider calendar scope");
    }

    #[test]
    fn the_id_token_gives_a_name_and_an_email() {
        let claims = br#"{"email":"a@example.com","name":"Ansh Thakur","given_name":"Ansh"}"#;
        let tok = format!("h.{}.s", b64url(claims));
        assert_eq!(id_claims(&tok), ("Ansh".into(), "a@example.com".into()));
        assert_eq!(id_claims("nonsense"), (String::new(), String::new()));
    }

    #[test]
    fn the_browser_page_says_what_happened() {
        assert!(page(Outcome::Connected).contains("Notch is connected") && page(Outcome::Connected).starts_with("HTTP/1.1 200"));
        assert!(page(Outcome::Denied).contains("Access wasn't allowed"));
        assert!(!page(Outcome::Failed).contains("wasn't allowed"), "a failure after consent must not claim the user denied access");
        let p = page(Outcome::Connected);
        let (head, body) = p.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
    }

    #[test]
    fn protected_data_round_trips_and_is_not_stored_in_the_clear() {
        let secret = b"1//refresh-token-value";
        let blob = protect(secret).expect("DPAPI works for the current user");
        assert!(!blob.windows(secret.len()).any(|w| w == secret));
        assert_eq!(unprotect(&blob).unwrap(), secret);
        assert_eq!(unprotect(b"not a blob"), None);
    }
}
