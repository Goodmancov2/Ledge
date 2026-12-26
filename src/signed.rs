//! Files published on GitHub that Ledge will only trust when they carry its signature.
//! The private key never leaves the maker's Mac, so a stolen GitHub account is not enough.

use sha2::{Digest, Sha256};
use std::process::{Command, Stdio};

/// Made by `examples/sign.rs new`. Its private half is in the Keychain of the Mac that publishes.
const KEY: &str = include_str!("../update-key.pub");

/// Checks that `body` was signed for this `purpose`, so one kind of file can't stand in for another.
pub fn check(purpose: &str, body: &[u8], sig: &[u8]) -> Result<(), String> {
    check_with(KEY, purpose, body, sig)
}

pub fn check_with(key: &str, purpose: &str, body: &[u8], sig: &[u8]) -> Result<(), String> {
    let bad = |_| "It isn't signed by Ledge's maker. Nothing was changed.".to_string();
    let key = ed25519_compact::PublicKey::from_slice(&unhex(key)).map_err(bad)?;
    let sig = ed25519_compact::Signature::from_slice(&unhex(std::str::from_utf8(sig).unwrap_or(""))).map_err(bad)?;
    key.verify(message(purpose, body), &sig).map_err(bad)
}

/// A signed text and its signature in one file, so a cache can't pair an old one with a new one.
pub fn open(purpose: &str, file: &[u8]) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Signed {
        sig: String,
        body: String,
    }
    let s: Signed = serde_json::from_slice(file).map_err(|_| "GitHub's answer couldn't be read. Try again later.")?;
    check(purpose, s.body.as_bytes(), s.sig.as_bytes())?;
    Ok(s.body)
}

pub fn message(purpose: &str, body: &[u8]) -> Vec<u8> {
    [purpose.as_bytes(), b"\n", body].concat()
}

pub fn unhex(s: &str) -> Vec<u8> {
    let s = s.trim().as_bytes();
    s.chunks(2).map_while(|c| std::str::from_utf8(c).ok().and_then(|c| u8::from_str_radix(c, 16).ok())).collect()
}

pub fn sha256(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads over https only, redirects included. Tests may use local files.
pub fn fetch(url: &str, max: u64) -> Result<Vec<u8>, String> {
    curl(url, max, true).map_err(|c| match c {
        22 => "GitHub doesn't have that file just now. Try again later.".into(),
        63 => "The download is bigger than expected. Nothing was changed.".into(),
        _ => "GitHub can't be reached. Check your internet connection.".into(),
    })
}

/// For plugins: the one address that was checked, following no redirect to another.
pub fn get(url: &str, max: u64) -> Result<Vec<u8>, String> {
    curl(url, max, false).map_err(|c| match c {
        22 => "The server refused the request".into(),
        63 => "The answer is too big".into(),
        _ => "No connection".into(),
    })
}

fn curl(url: &str, max: u64, follow: bool) -> Result<Vec<u8>, i32> {
    let protocols = if cfg!(debug_assertions) { "=https,file" } else { "=https" };
    let out = Command::new("/usr/bin/curl")
        // -q: ignore any .curlrc
        .args(["-q", "-g", "-fsS", if follow { "-L" } else { "--no-location" }])
        .args(["--proto", protocols, "--proto-redir", "=https", "--max-redirs", "5", "--connect-timeout", "15", "--max-time", if follow { "120" } else { "20" }])
        .args(["-A", "Ledge", "--max-filesize", &max.to_string(), "--", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| -1)?;
    match out.status.code() {
        Some(0) if out.stdout.len() as u64 <= max => Ok(out.stdout),
        Some(0) => Err(63),
        c => Err(c.unwrap_or(-1)),
    }
}

/// "1.2.3" as numbers. Anything else is refused.
pub fn version(s: &str) -> Option<[u32; 3]> {
    let v: Vec<u32> = s.split('.').map(|p| p.parse().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<_>>()?;
    v.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_signature_passes() {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let (mine, other) = (ed25519_compact::KeyPair::from_seed([7; 32].into()), ed25519_compact::KeyPair::from_seed([8; 32].into()));
        let key = hex(&mine.pk[..]);
        let sig = hex(&mine.sk.sign(message("a", b"body"), None)[..]);
        assert!(check_with(&key, "a", b"body", sig.as_bytes()).is_ok());
        assert!(check_with(&key, "a", b"bodY", sig.as_bytes()).is_err());
        assert!(check_with(&key, "b", b"body", sig.as_bytes()).is_err());
        assert!(check_with(&key, "a", b"body", hex(&other.sk.sign(message("a", b"body"), None)[..]).as_bytes()).is_err());
        for junk in ["", "zz", "00"] {
            assert!(check_with(&key, "a", b"body", junk.as_bytes()).is_err());
        }
    }

    #[test]
    fn versions() {
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["1.2", "1.2.3.4", "1.2.x", "../1.2.3", "+1.2.3", ""] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }
}
