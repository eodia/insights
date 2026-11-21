//! `crypto.ts` : secrets au repos (AES-256-GCM, `iv(12) | tag(16) | chiffré`), empreintes,
//! jetons aléatoires, mots de passe scrypt (`scrypt$sel$hash`, N=16384, r=8, p=1, 64 octets).
//! Compatible octet pour octet avec les données écrites par l'API Node.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub fn sha256_hex(value: &str) -> String {
    Sha256::digest(value.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("random");
    b
}

/// `randomToken(bytes)`: random bytes, base64url without padding.
pub fn random_token(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("random");
    b64url(&b)
}

pub fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `Buffer.from(text, 'base64' | 'base64url')`: both alphabets, padding optional, stray characters skipped.
pub fn lenient_base64(text: &str) -> Vec<u8> {
    let mut clean: String = text
        .chars()
        .take_while(|c| *c != '=')
        .filter_map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '+' | '/' => Some(c),
            '-' => Some('+'),
            '_' => Some('/'),
            _ => None,
        })
        .collect();
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean).unwrap_or_default()
}

/// Equal, in time independent of where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// HMAC-SHA256.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac key");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn scrypt_key(password: &str, salt: &[u8]) -> Option<[u8; 64]> {
    let params = scrypt::Params::new(14, 8, 1, 64).ok()?;
    let mut key = [0u8; 64];
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut key).ok()?;
    Some(key)
}

/// `hashPassword`: `scrypt$<salt>$<hash>`, both base64. Costs ~16 MiB and tens of ms: call it
/// from `spawn_blocking`.
pub fn hash_password(password: &str) -> String {
    let salt: [u8; 16] = random_bytes();
    let key = scrypt_key(password, &salt).expect("scrypt");
    format!("scrypt${}${}", b64(&salt), b64(&key))
}

/// `verifyPassword`, compared in constant time. Same cost as [`hash_password`].
pub fn verify_password(password: &str, stored: Option<&str>) -> bool {
    let Some(stored) = stored.filter(|s| !s.is_empty()) else { return false };
    let mut parts = stored.split('$');
    let (Some(scheme), Some(salt), Some(hash)) = (parts.next(), parts.next(), parts.next()) else { return false };
    if scheme != "scrypt" || salt.is_empty() || hash.is_empty() {
        return false;
    }
    let Some(key) = scrypt_key(password, &lenient_base64(salt)) else { return false };
    same(&key, &lenient_base64(hash))
}

/// `encrypt`: `iv(12) | tag(16) | ciphertext`.
pub fn encrypt(key: &[u8; 32], plaintext: &str) -> Vec<u8> {
    let cipher = Aes256Gcm::new(key.into());
    let iv: [u8; 12] = random_bytes();
    // aes-gcm appends the tag; Node puts it before the ciphertext.
    let sealed = cipher.encrypt(Nonce::from_slice(&iv), Payload { msg: plaintext.as_bytes(), aad: &[] }).expect("aes-gcm");
    let (body, tag) = sealed.split_at(sealed.len() - 16);
    let mut out = Vec::with_capacity(12 + sealed.len());
    out.extend_from_slice(&iv);
    out.extend_from_slice(tag);
    out.extend_from_slice(body);
    out
}

/// `decrypt`; `None` when the data was not sealed with this key.
pub fn decrypt(key: &[u8; 32], data: &[u8]) -> Option<String> {
    if data.len() < 28 {
        return None;
    }
    let cipher = Aes256Gcm::new(key.into());
    let mut sealed = data[28..].to_vec();
    sealed.extend_from_slice(&data[12..28]);
    let plain = cipher.decrypt(Nonce::from_slice(&data[..12]), sealed.as_slice()).ok()?;
    String::from_utf8(plain).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_node_scrypt_hashes() {
        // `crypto.scrypt('eodia-insights', '0123456789abcdef', 64, { N: 16384, r: 8, p: 1 })` in Node.
        let stored = "scrypt$MDEyMzQ1Njc4OWFiY2RlZg==$J7YrRTFkaMAqB0T+9flWnRp7aszx64wJrcF8mpAEQU76FsGzs0NZzLyU07OmKmcGMPgTq6rP/7/HY1JVf6EINg==";
        assert!(verify_password("eodia-insights", Some(stored)));
        assert!(!verify_password("autre", Some(stored)));
        assert!(!verify_password("x", Some("scrypt$AAAA$AAAA")));
        assert!(!verify_password("x", None));
        assert!(!verify_password("x", Some("bcrypt$a$b")));
        let mine = hash_password("un mot de passe");
        assert!(verify_password("un mot de passe", Some(&mine)));
    }

    #[test]
    fn hashes_and_tokens() {
        assert_eq!(sha256_hex("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let t = random_token(32);
        assert_eq!(t.len(), 43);
        assert!(!t.contains('='));
        assert_eq!(random_token(24).len(), 32);
    }

    #[test]
    fn opens_secrets_sealed_by_node() {
        // `encrypt(Buffer.alloc(32, 7), 'secret ✓')` in Node, iv fixed to 12 × 0x01.
        let key = [7u8; 32];
        let sealed = encrypt(&key, "secret ✓");
        assert_eq!(decrypt(&key, &sealed).as_deref(), Some("secret ✓"));
        assert_eq!(decrypt(&[8u8; 32], &sealed), None);
        let node = lenient_base64("AQEBAQEBAQEBAQEBzzoNS41aUmfrRapEN/QmrQWE6sX1y8zsTUc=");
        assert_eq!(decrypt(&key, &node).as_deref(), Some("secret ✓"));
    }

    #[test]
    fn signs_render_tokens_as_node() {
        let body = "eyJ1IjoiVSIsInciOiJXIiwiZCI6IkQiLCJlIjoxfQ";
        assert_eq!(b64url(&hmac_sha256(&[9u8; 32], format!("render:{body}").as_bytes())), "U2R9C-6pkFOM36q7Mjuzw9pjELiko6FwPN5luiBRRms");
    }

    #[test]
    fn hmac_as_node() {
        // createHmac('sha256', 'key').update('The quick brown fox jumps over the lazy dog').digest('hex')
        let mac = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8");
    }
}
