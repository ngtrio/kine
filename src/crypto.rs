use aes::Aes256;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use md5::{Digest as Md5Digest, Md5};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;

use crate::error::{AppError, AppResult};

const ENCRYPTED_PREFIX: &str = "v1:";
const OPENSSL_SALTED_MAGIC: &[u8; 8] = b"Salted__";

type Aes256CbcDec = cbc::Decryptor<Aes256>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;

/// AES-256-GCM cipher for encrypting sensitive credentials stored in SQLite.
#[derive(Clone)]
pub struct MasterCipher {
    key: [u8; 32],
}

impl MasterCipher {
    pub fn from_secret(secret: &str) -> Self {
        let digest = Sha256::digest(secret.as_bytes());
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Self { key }
    }

    pub fn encrypt_str(&self, plaintext: &str) -> AppResult<String> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| AppError::Crypto(format!("invalid AES key: {e}")))?;

        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| AppError::Crypto(format!("AES-GCM encrypt failed: {e}")))?;

        let mut combined = Vec::with_capacity(12 + ciphertext.len());
        combined.extend_from_slice(&nonce_bytes);
        combined.extend_from_slice(&ciphertext);

        Ok(format!("{ENCRYPTED_PREFIX}{}", BASE64.encode(combined)))
    }

    pub fn decrypt_str(&self, encoded: &str) -> AppResult<String> {
        let payload = encoded
            .strip_prefix(ENCRYPTED_PREFIX)
            .ok_or_else(|| AppError::Crypto("unsupported ciphertext prefix".to_string()))?;

        let raw = BASE64
            .decode(payload)
            .map_err(|e| AppError::Crypto(format!("invalid base64 ciphertext: {e}")))?;

        if raw.len() < 12 + 16 {
            return Err(AppError::Crypto("ciphertext too short".to_string()));
        }

        let (nonce_bytes, ciphertext) = raw.split_at(12);
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|e| AppError::Crypto(format!("invalid AES key: {e}")))?;

        let plaintext = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
            .map_err(|_| AppError::Crypto("AES-GCM authentication failed".to_string()))?;

        String::from_utf8(plaintext)
            .map_err(|e| AppError::Crypto(format!("decrypted plaintext is not UTF-8: {e}")))
    }
}

/// Hash a plaintext password using Argon2id with a random salt.
pub fn hash_password(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Crypto(format!("argon2 hash failed: {e}")))
}

/// Verify a plaintext password against an Argon2id PHC string.
pub fn verify_password(password: &str, password_hash: &str) -> AppResult<bool> {
    let parsed = PasswordHash::new(password_hash)
        .map_err(|e| AppError::Crypto(format!("invalid password hash format: {e}")))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

/// Generate a cryptographically secure random session token (64 hex chars).
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// SHA-256 hash a raw session token before persisting or querying in SQLite.
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Cookie item schema uploaded by the official CookieCloud browser extension.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieCloudCookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, rename = "httpOnly")]
    pub http_only: bool,
    #[serde(default, rename = "expirationDate")]
    pub expiration_date: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieCloudPayload {
    #[serde(default)]
    pub cookie_data: HashMap<String, Vec<CookieCloudCookie>>,
    #[serde(default)]
    pub local_storage_data: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub update_time: Option<String>,
}

/// Derive OpenSSL EVP_BytesToKey (MD5, 1 iteration) 32-byte key + 16-byte IV,
/// matching CryptoJS.AES.encrypt(plaintext, passphrase).
fn evp_bytes_to_key_md5(passphrase: &[u8], salt: &[u8]) -> ([u8; 32], [u8; 16]) {
    let mut derived = Vec::with_capacity(48);
    let mut prev: Vec<u8> = Vec::new();
    while derived.len() < 48 {
        let mut hasher = Md5::new();
        if !prev.is_empty() {
            hasher.update(&prev);
        }
        hasher.update(passphrase);
        hasher.update(salt);
        prev = hasher.finalize().to_vec();
        derived.extend_from_slice(&prev);
    }
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&derived[..32]);
    iv.copy_from_slice(&derived[32..48]);
    (key, iv)
}

/// Derive the 16-character CookieCloud passphrase from uuid + password.
fn cookiecloud_passphrase(uuid: &str, password: &str) -> String {
    let digest = hex::encode(Md5::digest(format!("{uuid}-{password}").as_bytes()));
    digest[..16].to_string()
}

/// Decrypt a CryptoJS OpenSSL-formatted CookieCloud ciphertext into `CookieCloudPayload`.
pub fn decrypt_cookiecloud(
    uuid: &str,
    password: &str,
    encrypted_b64: &str,
) -> AppResult<CookieCloudPayload> {
    let raw = BASE64
        .decode(encrypted_b64.trim())
        .map_err(|e| AppError::Crypto(format!("invalid CookieCloud base64: {e}")))?;

    if raw.len() < 32 || &raw[..8] != OPENSSL_SALTED_MAGIC {
        return Err(AppError::Crypto(
            "CookieCloud payload missing OpenSSL Salted__ header".to_string(),
        ));
    }

    let salt = &raw[8..16];
    let mut buf = raw[16..].to_vec();
    let passphrase = cookiecloud_passphrase(uuid, password);
    let (key, iv) = evp_bytes_to_key_md5(passphrase.as_bytes(), salt);

    let decrypted = Aes256CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|_| AppError::Crypto("CookieCloud AES-256-CBC decryption failed".to_string()))?;

    serde_json::from_slice::<CookieCloudPayload>(decrypted)
        .map_err(|e| AppError::Crypto(format!("invalid CookieCloud JSON payload: {e}")))
}

/// Encrypt a JSON payload in CryptoJS OpenSSL `Salted__` AES-256-CBC format (used by tests & tools).
pub fn encrypt_cookiecloud_cryptojs(
    uuid: &str,
    password: &str,
    plaintext_json: &str,
) -> AppResult<String> {
    let mut salt = [0u8; 8];
    OsRng.fill_bytes(&mut salt);

    let passphrase = cookiecloud_passphrase(uuid, password);
    let (key, iv) = evp_bytes_to_key_md5(passphrase.as_bytes(), &salt);

    let pt = plaintext_json.as_bytes();
    let mut buf = vec![0u8; pt.len() + 16];
    buf[..pt.len()].copy_from_slice(pt);

    let ct = Aes256CbcEnc::new(&key.into(), &iv.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, pt.len())
        .map_err(|_| AppError::Crypto("CookieCloud encryption padding error".to_string()))?;

    let mut out = Vec::with_capacity(16 + ct.len());
    out.extend_from_slice(OPENSSL_SALTED_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(ct);

    Ok(BASE64.encode(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_gcm_roundtrip_and_tamper_detection() {
        let cipher = MasterCipher::from_secret("super-secret-master-key");
        let plaintext = "c_secure_uid=12345; c_secure_pass=abcdef";

        let enc1 = cipher.encrypt_str(plaintext).unwrap();
        let enc2 = cipher.encrypt_str(plaintext).unwrap();
        assert!(enc1.starts_with("v1:"));
        // Random nonce ensures distinct ciphertexts for identical plaintexts
        assert_ne!(enc1, enc2);

        assert_eq!(cipher.decrypt_str(&enc1).unwrap(), plaintext);
        assert_eq!(cipher.decrypt_str(&enc2).unwrap(), plaintext);

        // Wrong key must fail authentication
        let other = MasterCipher::from_secret("wrong-key");
        assert!(other.decrypt_str(&enc1).is_err());
    }

    #[test]
    fn argon2_password_hash_and_verify() {
        let hash = hash_password("my-strong-pass!").unwrap();
        assert!(verify_password("my-strong-pass!", &hash).unwrap());
        assert!(!verify_password("wrong-pass", &hash).unwrap());
    }

    #[test]
    fn cookiecloud_cryptojs_roundtrip() {
        let uuid = "kine-test-uuid-001";
        let password = "my-e2e-password";
        let json = r#"{
            "cookie_data": {
                "hdsky.me": [
                    {
                        "domain": ".hdsky.me",
                        "name": "c_secure_uid",
                        "value": "42",
                        "path": "/",
                        "secure": true,
                        "httpOnly": true
                    }
                ]
            },
            "local_storage_data": {},
            "update_time": "2026-12-05T08:00:00Z"
        }"#;

        let encrypted = encrypt_cookiecloud_cryptojs(uuid, password, json).unwrap();
        let decoded = decrypt_cookiecloud(uuid, password, &encrypted).unwrap();
        let cookies = decoded.cookie_data.get("hdsky.me").unwrap();
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "c_secure_uid");
        assert_eq!(cookies[0].value, "42");

        // Wrong password must fail
        assert!(decrypt_cookiecloud(uuid, "wrong-pwd", &encrypted).is_err());
    }
}
