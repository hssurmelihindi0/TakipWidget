//! Devir (handoff): kota bitmeye yaklaşan bir oturumu başka araca/hesaba taşır.
//!
//! - Ne zaman ve hangi hedefe devredileceğine `autohandoff` karar verir; `Trigger` arayüzdeki öneri kartıdır.
//! - `execute` sohbetten bir devir paketi (Markdown) yazar ve hedef aracı o paketle yeni terminalde açar.

use crate::model::Message;
use crate::profiles::{self, Profile};
use crate::store::Store;
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trigger {
    /// Kartın kimliği (kapatmak için).
    pub key: String,
    pub from_profile: String,
    pub from_label: String,
    pub window: String,
    pub used_percent: f64,
    /// Devredilecek oturum (yoksa sadece uyarı).
    pub session_id: Option<String>,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
    /// Önerilen hedef profil.
    pub to_profile: Option<String>,
    pub to_label: Option<String>,
}

impl From<&crate::autohandoff::Decision> for Trigger {
    fn from(d: &crate::autohandoff::Decision) -> Self {
        Self {
            key: format!("auto:{}", d.session_key),
            from_profile: d.from_profile.clone(),
            from_label: d.from_label.clone(),
            window: d.window.clone(),
            used_percent: d.used_percent,
            session_id: Some(d.session_id.clone()),
            session_title: d.session_title.clone(),
            cwd: d.cwd.clone(),
            to_profile: d.to_profile.clone(),
            to_label: d.to_label.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoffResult {
    pub id: String,
    pub package_path: PathBuf,
    pub to_profile: String,
    pub launched: bool,
}

fn provider_name(id: &str) -> &str {
    match id {
        "claude_code" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        "opencode" => "OpenCode",
        "antigravity" => "Antigravity",
        "claude_web" => "claude.ai",
        "chatgpt_web" => "ChatGPT (web)",
        "gemini_web" => "Gemini (web)",
        x => x,
    }
}

pub fn profile_label(p: &Profile) -> String {
    if p.is_default() {
        provider_name(&p.provider).to_string()
    } else {
        format!("{} · {}", provider_name(&p.provider), p.name)
    }
}

fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git").args(args).current_dir(cwd).output().ok()?;
    // Baştaki boşluklar anlamlı (git status " M"); sadece sondakileri kırp. En fazla 40 satır.
    let out = String::from_utf8_lossy(&o.stdout);
    let mut lines: Vec<&str> = out.trim_end().lines().collect();
    if lines.len() > 40 {
        let more = lines.len() - 40;
        lines.truncate(40);
        return o.status.success().then(|| format!("{}\n… (+{more} satır)", lines.join("\n")));
    }
    o.status.success().then(|| lines.join("\n"))
}

/// Devir paketini Markdown olarak üretir.
pub fn build_package(from_label: &str, to_label: &str, session_id: &str, from_provider: &str, cwd: Option<&str>, msgs: &[Message]) -> String {
    let mut s = String::new();
    s += "# Devir paketi\n\n";
    s += &format!(
        "Bu iş **{}** üzerinde başladı ve kullanım kotası dolmak üzere olduğu için **{}** aracına devredildi.\n\
         Aşağıdaki bağlamı oku, çalışma dizinindeki güncel durumu (dosyalar, git) kendin doğrula ve \
         işi kaldığı yerden sürdür. Önceki asistanın söylediklerini doğrulanmış gerçek gibi kabul etme.\n\n",
        from_label, to_label
    );
    s += &format!("- Kaynak oturum: `{}` ({})\n", session_id, from_provider);
    s += &format!("- Kaynak cihaz: {}\n", crate::device_name());
    s += &format!("- Zaman: {}\n", Utc::now().to_rfc3339());
    match cwd {
        Some(c) if c.starts_with("http") => s += &format!("- Kaynak sohbet: {c} (web sohbeti; dosya bağlamı yok)\n"),
        Some(c) => s += &format!("- Çalışma dizini (kaynak cihazda): `{c}` — bu cihazda yoksa aynı projeyi bul (ör. git remote ile)\n"),
        None => {}
    }

    if let Some(goal) = msgs.iter().find(|m| m.role == "user") {
        s += &format!("\n## İlk istek (asıl hedef)\n\n{}\n", goal.text);
    }

    if let Some(c) = cwd.filter(|c| !c.starts_with("http")).map(Path::new).filter(|p| p.is_dir()) {
        if let Some(branch) = git(c, &["rev-parse", "--abbrev-ref", "HEAD"]) {
            s += &format!("\n## Git durumu (dal: `{branch}`)\n\n");
            if let Some(remote) = git(c, &["remote", "get-url", "origin"]) {
                s += &format!("Uzak depo: `{remote}`\n\n");
            }
            s += "```\n";
            s += &git(c, &["status", "--short"]).filter(|x| !x.is_empty()).unwrap_or_else(|| "(temiz)".into());
            s += "\n```\n";
            if let Some(stat) = git(c, &["diff", "--stat", "HEAD"]).filter(|x| !x.is_empty()) {
                s += &format!("\nCommit edilmemiş değişiklikler:\n\n```\n{stat}\n```\n");
            }
            if let Some(log) = git(c, &["log", "--oneline", "-5"]) {
                s += &format!("\nSon commit'ler:\n\n```\n{log}\n```\n");
            }
        }
    }

    // Son mesajlar: toplam ~24k karakteri geçmeyecek şekilde sondan geriye.
    let mut tail: Vec<&Message> = vec![];
    let mut budget = 24_000usize;
    for m in msgs.iter().rev() {
        let n = m.text.len();
        if n > budget && !tail.is_empty() {
            break;
        }
        budget = budget.saturating_sub(n);
        tail.push(m);
        if tail.len() >= 20 {
            break;
        }
    }
    tail.reverse();
    s += &format!("\n## Son konuşma ({} mesaj)\n", tail.len());
    for m in tail {
        let who = if m.role == "user" { "Kullanıcı" } else { "Asistan" };
        s += &format!("\n### {who}\n\n{}\n", m.text);
    }
    s += "\n## Şimdi\n\nKısaca nerede kalındığını özetle, sonra bir sonraki adımla devam et.\n";
    s
}

/// Hazırlanmış (henüz başlatılmamış) devir paketi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prepared {
    pub from_profile: String,
    pub from_provider: String,
    pub session_id: String,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
    pub package: String,
}

pub fn is_web(provider: &str) -> bool {
    provider.ends_with("_web")
}

/// Hedef profil bu cihazda başlatılabilir mi (komutu var mı)?
pub fn target_available(to: &Profile) -> bool {
    if is_web(&to.provider) {
        return true;
    }
    crate::providers::for_profile(to).is_some_and(|d| crate::launch::find_in_path(&d.launch_argv(None)[0]).is_some())
}

/// Yerel bir oturumdan devir paketi üretir.
pub fn prepare(from_profile: &str, session_id: &str, to_label: &str) -> Result<Prepared> {
    let from = profiles::get(from_profile).ok_or_else(|| anyhow!("profil yok: {from_profile}"))?;
    let src = crate::providers::for_profile(&from).ok_or_else(|| anyhow!("adaptör yok"))?;
    let msgs = src.transcript(session_id)?;
    let info = src
        .sessions(Utc::now() - chrono::Duration::days(30))
        .ok()
        .and_then(|v| v.into_iter().find(|s| s.id == session_id));
    let cwd = info.as_ref().and_then(|s| s.cwd.clone());
    let package = build_package(&profile_label(&from), to_label, session_id, &from.provider, cwd.as_deref(), &msgs);
    Ok(Prepared {
        from_profile: from.id.clone(),
        from_provider: from.provider.clone(),
        session_id: session_id.into(),
        session_title: info.and_then(|s| s.title),
        cwd,
        package,
    })
}

fn copy_to_clipboard(text: &str) -> Result<()> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text.to_string()))
        .map_err(|e| anyhow!("panoya kopyalanamadı: {e}"))
}

/// Paketi diske yazar ve hedef profili başlatır (terminal; web hedefte panoya kopyalayıp siteyi açar).
pub fn launch_package(p: &Prepared, to_profile: &str, mode: &str) -> Result<HandoffResult> {
    let to = profiles::get(to_profile).ok_or_else(|| anyhow!("bu cihazda profil yok: {to_profile}"))?;
    let dst = crate::providers::for_profile(&to).ok_or_else(|| anyhow!("adaptör yok"))?;
    if !target_available(&to) {
        bail!("{} komutu bu cihazda bulunamadı; hedef araç kurulu değil", profile_label(&to));
    }
    let id = format!("{}-{}", Utc::now().format("%Y%m%d-%H%M%S"), p.session_id.chars().take(8).collect::<String>());
    let dir = crate::data_dir().join("handoffs");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.md"));
    std::fs::write(&path, &p.package)?;

    let launched = if is_web(&to.provider) {
        // Web sohbeti yerel dosya okuyamaz: paketi panoya kopyala, yeni sohbeti aç.
        copy_to_clipboard(&p.package)?;
        let url = dst.launch_argv(None).remove(0);
        crate::launch::open_url(&url).is_ok()
    } else {
        let prompt = format!(
            "Başka bir AI aracından devralınan bir işe devam ediyorsun. Önce şu dosyadaki devir paketini oku: {}  Sonra nerede kalındığını kısaca özetleyip işe devam et.",
            path.display()
        );
        let work_dir = p.cwd.as_deref().filter(|c| !c.starts_with("http")).map(PathBuf::from).filter(|d| d.is_dir()).or_else(dirs::home_dir);
        crate::launch::open_terminal(work_dir.as_deref(), &to.env(), &dst.launch_argv(Some(&prompt)), &format!("Devir: {}", profile_label(&to)))
            .is_ok()
    };

    if let Ok(st) = Store::open_default() {
        let _ = st.conn.execute(
            "INSERT OR REPLACE INTO handoffs VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![id, Utc::now().to_rfc3339(), p.from_profile, to.id, p.session_id, p.cwd, mode, path.to_string_lossy()],
        );
    }
    Ok(HandoffResult { id, package_path: path, to_profile: to.id, launched })
}

/// Yerel devir: paket hazırla + bu cihazda başlat.
pub fn execute(from_profile: &str, session_id: &str, to_profile: &str, mode: &str) -> Result<HandoffResult> {
    if to_profile.is_empty() || to_profile == from_profile {
        bail!("geçerli bir hedef seçilmedi");
    }
    let to = profiles::get(to_profile).ok_or_else(|| anyhow!("profil yok: {to_profile}"))?;
    if !target_available(&to) {
        bail!("{} komutu bulunamadı; hedef araç kurulu değil", profile_label(&to));
    }
    let p = prepare(from_profile, session_id, &profile_label(&to))?;
    launch_package(&p, to_profile, mode)
}
