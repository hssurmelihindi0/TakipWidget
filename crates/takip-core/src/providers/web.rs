//! Web sohbetleri (claude.ai, chatgpt.com, gemini.google.com).
//!
//! Veriyi tarayıcı eklentisi yerel köprüye (bridge.rs) gönderir, köprü `~/.takip/web/<site>.json`
//! dosyasına yazar; bu adaptör o dosyayı okur. Devir için eklentinin gönderdiği sohbet metni
//! `~/.takip/web/chats/<site>/<oturum>.json` dosyasında tutulur.

use super::{clip, Provider};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const SITES: &[&str] = &["claude_web", "chatgpt_web", "gemini_web"];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebWindow {
    pub kind: String,
    pub label: Option<String>,
    pub used_percent: Option<f64>,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebSession {
    pub id: String,
    pub title: Option<String>,
    pub url: Option<String>,
    /// Sekme şu an açık mı?
    #[serde(default)]
    pub open: bool,
    pub last_activity: Option<DateTime<Utc>>,
}

/// Eklentinin gönderdiği site durumu.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebState {
    pub site: String,
    pub account: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub org: Option<String>,
    #[serde(default)]
    pub windows: Vec<WebWindow>,
    #[serde(default)]
    pub sessions: Vec<WebSession>,
    #[serde(default)]
    pub observed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebChat {
    pub title: Option<String>,
    pub url: Option<String>,
    pub messages: Vec<Message>,
}

pub struct Web {
    pub site: &'static str,
    /// `~/.takip/web`
    pub dir: PathBuf,
}

pub fn site_name(site: &str) -> &'static str {
    match site {
        "claude_web" => "claude.ai",
        "chatgpt_web" => "ChatGPT (web)",
        "gemini_web" => "Gemini (web)",
        _ => "web",
    }
}

pub fn new_chat_url(site: &str) -> &'static str {
    match site {
        "claude_web" => "https://claude.ai/new",
        "chatgpt_web" => "https://chatgpt.com/",
        _ => "https://gemini.google.com/app",
    }
}

fn safe(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(80).collect()
}

impl Web {
    pub fn new(site: &'static str) -> Self {
        Self { site, dir: crate::data_dir().join("web") }
    }
    fn state_path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.site))
    }
    pub fn load(&self) -> Option<WebState> {
        serde_json::from_str(&std::fs::read_to_string(self.state_path()).ok()?).ok()
    }
    pub fn save(&self, mut st: WebState) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        st.observed_at = Some(Utc::now());
        // Oturum geçmişi: eski kayıtları koru, yenileri üzerine yaz (son 50).
        if let Some(prev) = self.load() {
            for s in prev.sessions {
                if !st.sessions.iter().any(|x| x.id == s.id) {
                    st.sessions.push(WebSession { open: false, ..s });
                }
            }
        }
        st.sessions.sort_by(|a, b| b.last_activity.cmp(&a.last_activity));
        st.sessions.truncate(50);
        std::fs::write(self.state_path(), serde_json::to_string(&st)?)?;
        Ok(())
    }
    fn chat_path(&self, id: &str) -> PathBuf {
        self.dir.join("chats").join(self.site).join(format!("{}.json", safe(id)))
    }
    pub fn save_chat(&self, id: &str, chat: &WebChat) -> Result<()> {
        let p = self.chat_path(id);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, serde_json::to_string(chat)?)?;
        Ok(())
    }
}

impl Provider for Web {
    fn id(&self) -> &'static str {
        self.site
    }
    fn name(&self) -> &'static str {
        site_name(self.site)
    }
    fn detect(&self) -> bool {
        self.load().and_then(|s| s.observed_at).is_some_and(|t| Utc::now() - t < Duration::days(7))
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        let st = self.load()?;
        Some(crate::model::AccountInfo {
            email: st.email.clone(),
            plan: st.plan.clone(),
            org: st.org.clone(),
            auth: Some("Tarayıcı oturumu".into()),
            account_id: st.account.clone(),
            ..Default::default()
        })
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        let Some(st) = self.load() else { return Ok(vec![]) };
        let observed = st.observed_at.unwrap_or_else(Utc::now);
        Ok(st
            .windows
            .into_iter()
            .map(|w| LimitWindow {
                provider: self.site.into(),
                account: st.account.clone(),
                kind: match w.kind.as_str() {
                    "five_hour" => WindowKind::FiveHour,
                    "weekly" => WindowKind::Weekly,
                    "daily" => WindowKind::Daily,
                    _ => WindowKind::Other,
                },
                label: w.label,
                // Sıfırlanma geçtiyse eski yüzde geçersiz.
                used_percent: if w.resets_at.is_some_and(|r| r <= Utc::now()) { Some(0.0) } else { w.used_percent },
                tokens_used: None,
                resets_at: w.resets_at.filter(|r| *r > Utc::now()),
                source: "browser-extension".into(),
                observed_at: observed,
            })
            .collect())
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        let Some(st) = self.load() else { return Ok(vec![]) };
        let fresh = st.observed_at.is_some_and(|t| Utc::now() - t < Duration::minutes(3));
        Ok(st
            .sessions
            .into_iter()
            .filter(|s| s.last_activity.is_none_or(|t| t >= since) || s.open)
            .map(|s| SessionInfo {
                provider: self.site.into(),
                id: s.id,
                title: s.title,
                cwd: s.url,
                origin: Some("web".into()),
                model: None,
                started_at: None,
                last_activity: s.last_activity,
                active: fresh && s.open,
            })
            .collect())
    }

    fn token_events(&self, _since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        Ok(vec![])
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        let s = std::fs::read_to_string(self.chat_path(session_id))
            .map_err(|_| anyhow::anyhow!("bu web sohbetinin metni yok — eklentideki “Devret” ile gönderin"))?;
        let chat: WebChat = serde_json::from_str(&s)?;
        Ok(chat.messages.into_iter().map(|m| Message { text: clip(&m.text, 4000), ..m }).collect())
    }

    fn launch_argv(&self, _prompt: Option<&str>) -> Vec<String> {
        // Web hedef: handoff::launch_package paketi panoya kopyalayıp bu adresi açar.
        vec![new_chat_url(self.site).into()]
    }
}
