//! Devir paketleri için uçtan uca şifreleme.
//!
//! Anahtar = Argon2id(parola, tuz = "takipwidget:" + Supabase kullanıcı kimliği), 32 bayt.
//! Parola hiçbir yere yazılmaz; türetilen anahtar `~/.takip/sync-key` dosyasında (0600) tutulur.
//! Şifreleme: XChaCha20-Poly1305, çıktı = base64(24 bayt nonce || şifreli metin).

use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, AeadCore, KeyInit, OsRng},
    XChaCha20Poly1305, XNonce,
};
use std::path::PathBuf;

fn key_path() -> PathBuf {
    crate::data_dir().join("sync-key")
}

pub fn derive_key(passphrase: &str, user_id: &str) -> Result<[u8; 32]> {
    if passphrase.chars().count() < 8 {
        bail!("parola en az 8 karakter olmalı");
    }
    let salt = format!("takipwidget:{user_id}");
    let mut key = [0u8; 32];
    argon2::Argon2::default()
        .hash_password_into(passphrase.as_bytes(), salt.as_bytes(), &mut key)
        .map_err(|e| anyhow!("anahtar türetilemedi: {e}"))?;
    Ok(key)
}

pub fn save_key(key: &[u8; 32]) -> Result<()> {
    std::fs::create_dir_all(crate::data_dir())?;
    let p = key_path();
    std::fs::write(&p, B64.encode(key))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn load_key() -> Option<[u8; 32]> {
    let s = std::fs::read_to_string(key_path()).ok()?;
    B64.decode(s.trim()).ok()?.try_into().ok()
}

pub fn has_key() -> bool {
    load_key().is_some()
}

pub fn forget_key() -> Result<()> {
    let p = key_path();
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

pub fn encrypt(key: &[u8; 32], plain: &str) -> Result<String> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = cipher.encrypt(&nonce, plain.as_bytes()).map_err(|_| anyhow!("şifreleme hatası"))?;
    let mut out = nonce.to_vec();
    out.extend(ct);
    Ok(B64.encode(out))
}

pub fn decrypt(key: &[u8; 32], data: &str) -> Result<String> {
    let raw = B64.decode(data.trim()).map_err(|_| anyhow!("bozuk paket"))?;
    if raw.len() < 25 {
        bail!("bozuk paket");
    }
    let (nonce, ct) = raw.split_at(24);
    let plain = XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), ct)
        .map_err(|_| anyhow!("paket çözülemedi — cihazlardaki şifreleme parolası farklı olabilir"))?;
    Ok(String::from_utf8(plain)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_wrong_key() {
        let k = derive_key("dogru-parola-123", "u1").unwrap();
        let c = encrypt(&k, "merhaba dünya").unwrap();
        assert_eq!(decrypt(&k, &c).unwrap(), "merhaba dünya");
        let k2 = derive_key("yanlis-parola-123", "u1").unwrap();
        assert!(decrypt(&k2, &c).is_err());
        let k3 = derive_key("dogru-parola-123", "u2").unwrap();
        assert!(decrypt(&k3, &c).is_err());
        assert!(derive_key("kisa", "u1").is_err());
    }
}
