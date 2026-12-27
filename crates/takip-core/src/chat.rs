//! Sohbetler: bir sohbeti açma (kaldığı yerden devam) ve sohbete mesaj gönderme.
//!
//! - CLI araçları: "aç" yeni terminalde etkileşimli devam eder; "mesaj" aracı arka planda bir tur
//!   çalıştırır (`claude -p --resume`, `codex exec resume`...) ve yanıtı döndürür.
//! - Web sohbetleri: "aç" sohbet adresini tarayıcıda açar; "mesaj" tarayıcı eklentisine iletilir,
//!   eklenti sohbet sekmesinde yazıp gönderir (yanıt sayfada görünür).

use crate::profiles;
use anyhow::{anyhow, Result};
use std::path::PathBuf;

/// Bir mesaj turu için en uzun bekleme.
pub const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn work_dir(cwd: Option<&str>) -> Option<PathBuf> {
    cwd.filter(|c| !c.starts_with("http")).map(PathBuf::from).filter(|p| p.is_dir()).or_else(dirs::home_dir)
}

/// Sohbeti bu cihazda açar.
pub fn open(profile_id: &str, session_id: &str, cwd: Option<&str>) -> Result<()> {
    let prof = profiles::get(profile_id).ok_or_else(|| anyhow!("profil yok: {profile_id}"))?;
    if crate::handoff::is_web(&prof.provider) {
        let url = cwd.filter(|c| c.starts_with("https://")).map(String::from).unwrap_or_else(|| crate::providers::web::new_chat_url(&prof.provider).into());
        return crate::launch::open_url(&url);
    }
    let p = crate::providers::for_profile(&prof).ok_or_else(|| anyhow!("adaptör yok"))?;
    let argv = p.resume_argv(session_id).ok_or_else(|| anyhow!("{} sohbetleri bu yolla açılamıyor", p.name()))?;
    crate::launch::open_terminal(work_dir(cwd).as_deref(), &prof.env(), &argv, &format!("{} sohbeti", p.name()))?;
    Ok(())
}

/// Sohbete mesaj gönderir; CLI araçlarında yanıtı döndürür (uzun sürebilir, ayrı iş parçacığında çağırın).
pub fn send(profile_id: &str, session_id: &str, cwd: Option<&str>, text: &str, allow_edits: bool) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        anyhow::bail!("mesaj boş");
    }
    let prof = profiles::get(profile_id).ok_or_else(|| anyhow!("profil yok: {profile_id}"))?;
    if crate::handoff::is_web(&prof.provider) {
        let open_now = crate::bridge::queue_web_message(&prof.provider, session_id, text);
        if !open_now {
            if let Some(u) = cwd.filter(|c| c.starts_with("https://")) {
                crate::launch::open_url(u)?;
            }
            return Ok("Sohbet sekmesi açılıyor; açılınca eklenti mesajı yazıp gönderecek. Yanıt tarayıcıda görünecek.".into());
        }
        return Ok("Mesaj tarayıcıdaki sohbete iletildi; yanıt tarayıcıda görünecek.".into());
    }
    let p = crate::providers::for_profile(&prof).ok_or_else(|| anyhow!("adaptör yok"))?;
    let argv = p.send_argv(session_id, text, allow_edits).ok_or_else(|| anyhow!("{} sohbetine mesaj gönderilemiyor", p.name()))?;
    crate::launch::run_captured(work_dir(cwd).as_deref(), &prof.env(), &argv, SEND_TIMEOUT)
}

/// Başka cihazdan gelen bir komutu bu cihazda çalıştırır ve sonucu buluta yazar.
pub fn run_remote(client: &crate::sync::Client, c: &crate::sync::RemoteCommand) {
    let _ = client.update_command(&c.id, "running", None, None);
    let res = match c.kind.as_str() {
        "open" => open(&c.profile, &c.session_id, c.cwd.as_deref()).map(|_| "Sohbet açıldı".to_string()),
        "message" => crate::crypto::load_key()
            .ok_or_else(|| anyhow!("bu cihazda şifreleme parolası girilmemiş"))
            .and_then(|k| crate::crypto::decrypt(&k, c.payload.as_deref().unwrap_or("")))
            .and_then(|text| send(&c.profile, &c.session_id, c.cwd.as_deref(), &text, c.allow_edits)),
        k => Err(anyhow!("bilinmeyen komut: {k}")),
    };
    let _ = match res {
        Ok(out) => client.update_command(&c.id, "done", Some(&out), None),
        Err(e) => client.update_command(&c.id, "failed", None, Some(e.to_string())),
    };
}
