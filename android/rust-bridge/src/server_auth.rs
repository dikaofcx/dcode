//! In-memory authentication for the Dcode local server.
//!
//! Pairing codes and sessions are intentionally not persisted: a process restart
//! invalidates them. Call `create_pair` only after the caller has successfully
//! verified Basic Auth. Session and pairing secrets are never formatted or logged.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const DEFAULT_PASSWORD: &str = "DK123";
const PAIR_TTL: Duration = Duration::from_secs(5 * 60);
const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Debug)]
pub struct PairingGrant {
    /// Opaque, single-use pairing code. Treat as a secret; do not log it.
    pub code: String,
}

#[derive(Debug)]
pub struct SessionGrant {
    /// Opaque session credential. Expose only to the authenticated caller.
    pub token: String,
}

struct PairEntry {
    expires: Instant,
}
struct SessionEntry {
    expires: Instant,
}
struct State {
    password: Vec<u8>,
    pairs: HashMap<String, PairEntry>,
    sessions: HashMap<String, SessionEntry>,
}

/// Dcode server authentication state. All secrets and grants live in memory only.
pub struct ServerAuth {
    state: Mutex<State>,
}

impl ServerAuth {
    /// `None` uses the fallback password `DK123`; a configured password overrides it.
    pub fn new(configured_password: Option<&str>) -> Self {
        Self {
            state: Mutex::new(State {
                password: configured_password
                    .unwrap_or(DEFAULT_PASSWORD)
                    .as_bytes()
                    .to_vec(),
                pairs: HashMap::new(),
                sessions: HashMap::new(),
            }),
        }
    }

    /// Verify an HTTP `Authorization: Basic ...` header for the fixed username `dcode`.
    pub fn verify_basic_header(&self, header: Option<&str>) -> bool {
        let Some(value) = header else { return false };
        let Some((scheme, encoded)) = value.split_once(' ') else {
            return false;
        };
        if !scheme.eq_ignore_ascii_case("Basic") {
            return false;
        }
        let Some(decoded) = decode_base64(encoded) else {
            return false;
        };
        let Some(colon) = decoded.iter().position(|b| *b == b':') else {
            return false;
        };
        let username = &decoded[..colon];
        let password = &decoded[colon + 1..];
        let Ok(state) = self.state.lock() else {
            return false;
        };
        constant_time_eq(username, b"dcode") & constant_time_eq(password, &state.password)
    }

    /// Verify a password supplied by the in-app server settings panel.
    pub fn verify_password(&self, password: &str) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        constant_time_eq(password.as_bytes(), &state.password)
    }

    /// Check the active password for public-tunnel use without returning or logging it.
    /// The minimum is twelve Unicode scalar values, and the fallback password is never allowed.
    pub fn permits_public_tunnel(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        let Ok(password) = std::str::from_utf8(&state.password) else {
            return false;
        };
        password != DEFAULT_PASSWORD && password.chars().count() >= 12
    }

    /// Create a five-minute, single-use pairing code.
    /// The caller must have already authenticated with `verify_basic_header`.
    pub fn create_pair(&self) -> PairingGrant {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        state.pairs.retain(|_, entry| entry.expires > now);
        let code = loop {
            let candidate = random_hex(32);
            if !state.pairs.contains_key(&candidate) {
                break candidate;
            }
        };
        state.pairs.insert(
            code.clone(),
            PairEntry {
                expires: now + PAIR_TTL,
            },
        );
        PairingGrant { code }
    }

    /// Atomically consume a valid code and issue a 30-day session.
    pub fn consume_pair(&self, code: &str) -> Option<SessionGrant> {
        let mut state = self.state.lock().ok()?;
        let entry = state.pairs.remove(code)?;
        if entry.expires <= Instant::now() {
            return None;
        }
        let token = loop {
            let candidate = random_hex(32);
            if !state.sessions.contains_key(&candidate) {
                break candidate;
            }
        };
        state.sessions.insert(
            token.clone(),
            SessionEntry {
                expires: Instant::now() + SESSION_TTL,
            },
        );
        Some(SessionGrant { token })
    }

    /// Check a session token, removing it if expired.
    pub fn validate_session(&self, token: &str) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        match state.sessions.get(token) {
            Some(entry) if entry.expires > Instant::now() => true,
            Some(_) => {
                state.sessions.remove(token);
                false
            }
            None => false,
        }
    }

    /// Replace the configured/fallback password and revoke all existing grants.
    pub fn set_password(&self, configured_password: Option<&str>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.password = configured_password
            .unwrap_or(DEFAULT_PASSWORD)
            .as_bytes()
            .to_vec();
        state.pairs.clear();
        state.sessions.clear();
    }

    /// Format a session cookie. `Secure` is emitted only when `secure` is true.
    pub fn cookie_header(&self, grant: &SessionGrant, secure: bool) -> String {
        let mut value = format!(
            "dcode_session={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
            grant.token,
            SESSION_TTL.as_secs()
        );
        if secure {
            value.push_str("; Secure");
        }
        value
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut difference = a.len() ^ b.len();
    let width = a.len().max(b.len());
    for i in 0..width {
        difference |= usize::from(*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0));
    }
    difference == 0
}

/// Strict standard Base64 decoder. Rejects malformed padding and non-alphabet bytes.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_index, chunk) in bytes.chunks_exact(4).enumerate() {
        let last = chunk_index + 1 == bytes.len() / 4;
        let a = b64_value(chunk[0])?;
        let b = b64_value(chunk[1])?;
        let c_pad = chunk[2] == b'=';
        let d_pad = chunk[3] == b'=';
        if c_pad && !d_pad || (!last && (c_pad || d_pad)) {
            return None;
        }
        let c = if c_pad { 0 } else { b64_value(chunk[2])? };
        let d = if d_pad { 0 } else { b64_value(chunk[3])? };
        if c_pad && b & 0x0f != 0 || d_pad && !c_pad && c & 0x03 != 0 {
            return None;
        }
        out.push((a << 2) | (b >> 4));
        if !c_pad {
            out.push((b << 4) | (c >> 2));
        }
        if !d_pad {
            out.push((c << 6) | d);
        }
    }
    Some(out)
}
fn b64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Read cryptographic-quality bytes from the operating system CSPRNG.
fn random_hex(byte_count: usize) -> String {
    let mut bytes = vec![0u8; byte_count];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .expect("operating system randomness unavailable");
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(byte_count * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basic(user: &str, password: &str) -> String {
        let input = format!("{user}:{password}");
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = input.as_bytes();
        let mut encoded = String::new();
        for chunk in bytes.chunks(3) {
            let a = chunk[0];
            let b = *chunk.get(1).unwrap_or(&0);
            let c = *chunk.get(2).unwrap_or(&0);
            encoded.push(alphabet[(a >> 2) as usize] as char);
            encoded.push(alphabet[(((a & 3) << 4) | (b >> 4)) as usize] as char);
            encoded.push(if chunk.len() > 1 {
                alphabet[(((b & 15) << 2) | (c >> 6)) as usize] as char
            } else {
                '='
            });
            encoded.push(if chunk.len() > 2 {
                alphabet[(c & 63) as usize] as char
            } else {
                '='
            });
        }
        format!("Basic {encoded}")
    }

    #[test]
    fn default_override_and_basic_failures() {
        let auth = ServerAuth::new(None);
        assert!(auth.verify_basic_header(Some(&basic("dcode", "DK123"))));
        assert!(!auth.verify_basic_header(Some(&basic("dcode", "wrong"))));
        assert!(!auth.verify_basic_header(Some(&basic("other", "DK123"))));
        assert!(!auth.verify_basic_header(None));
        let overridden = ServerAuth::new(Some("custom"));
        assert!(overridden.verify_basic_header(Some(&basic("dcode", "custom"))));
        assert!(!overridden.verify_basic_header(Some(&basic("dcode", "DK123"))));
    }

    #[test]
    fn public_tunnel_policy_checks_active_password_and_minimum_strength() {
        assert!(!ServerAuth::new(None).permits_public_tunnel());
        assert!(!ServerAuth::new(Some("short-pass")).permits_public_tunnel());
        assert!(!ServerAuth::new(Some("DK123")).permits_public_tunnel());
        assert!(!ServerAuth::new(Some("🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂")).permits_public_tunnel());
        assert!(ServerAuth::new(Some("🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂")).permits_public_tunnel());
        assert!(ServerAuth::new(Some("abcdefghijkl")).permits_public_tunnel());
        assert!(ServerAuth::new(Some("strong-test-pass")).permits_public_tunnel());

        let auth = ServerAuth::new(Some("short-pass"));
        auth.set_password(Some("strong-test-pass"));
        assert!(auth.permits_public_tunnel());
        auth.set_password(Some("short-pass"));
        assert!(!auth.permits_public_tunnel());
    }

    #[test]
    fn pair_is_single_use_and_sessions_revoke_on_password_change() {
        let auth = ServerAuth::new(None);
        let pair = auth.create_pair();
        let session = auth.consume_pair(&pair.code).unwrap();
        assert!(auth.validate_session(&session.token));
        assert!(auth.consume_pair(&pair.code).is_none());
        auth.set_password(Some("new-password"));
        assert!(!auth.validate_session(&session.token));
        assert!(auth.consume_pair(&pair.code).is_none());
    }

    #[test]
    fn expired_and_unknown_pair_codes_are_rejected() {
        let auth = ServerAuth::new(None);
        let mut state = auth.state.lock().unwrap();
        state.pairs.insert(
            "expired".into(),
            PairEntry {
                expires: Instant::now() - Duration::from_secs(1),
            },
        );
        drop(state);
        assert!(auth.consume_pair("expired").is_none());
        assert!(auth.consume_pair("unknown").is_none());
    }

    #[test]
    fn cookie_flags_follow_transport_security() {
        let auth = ServerAuth::new(None);
        let grant = SessionGrant {
            token: "opaque".into(),
        };
        let plain = auth.cookie_header(&grant, false);
        assert!(plain.contains("HttpOnly"));
        assert!(plain.contains("SameSite=Strict"));
        assert!(plain.contains("Max-Age=2592000"));
        assert!(!plain.contains("Secure"));
        assert!(auth.cookie_header(&grant, true).ends_with("; Secure"));
    }
}
