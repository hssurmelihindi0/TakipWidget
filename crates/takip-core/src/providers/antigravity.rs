//! Google Antigravity (Desktop / Agent Manager + `agy` CLI) adaptörü.
//!
//! - Oturumlar: `~/.gemini/antigravity{,-cli}/conversation_summaries.db` (SQLite):
//!   `conversation_summaries(conversation_id, title, status, workspace_uris, last_modified_time,
//!    not_fully_idle, nesting_depth ...)`
//! - Sohbet metni (devir için): aynı DB'deki `conversations_fts_content` (c0=id, c1=parça sırası,
//!   c13=kullanıcı metni, c14=ajan metni).
//! - Kota: dosyada yok. Çalışan Antigravity'nin yerel dil sunucusu (`~/.gemini/antigravity/daemon/hub_*.json`
//!   içindeki port + CSRF anahtarı) `GetUserStatus` ile model başına `remainingFraction` ve `resetTime`
//!   döndürür. İstek yalnızca 127.0.0.1'e gider; anahtar hiçbir yere kaydedilmez.
//! - Token sayıları yerelde tutulmadığı için aylık token analizine katılmaz.

use super::{argv, clip, Provider};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::PathBuf;

pub struct Antigravity {
    /// `~/.gemini`
    pub gemini_dir: PathBuf,
}

fn open_ro(p: &std::path::Path) -> Option<Connection> {
    if !p.is_file() {
        return None;
    }
    // Uygulama çalışırken WAL kilitli olabilir; salt-okunur URI ile aç.
    let uri = format!("file:{}?mode=ro", p.to_string_lossy().replace('?', "%3f").replace('#', "%23"));
    Connection::open_with_flags(&uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .ok()
        .filter(|c| c.query_row("SELECT 1", [], |_| Ok(())).is_ok())
        .or_else(|| {
            let uri = format!("file:{}?immutable=1", p.to_string_lossy().replace('?', "%3f").replace('#', "%23"));
            Connection::open_with_flags(&uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI).ok()
        })
}

/// "2026-12-26 20:42:31.924602+00:00" → UTC
fn parse_dt(s: &str) -> Option<DateTime<Utc>> {
    if s.starts_with("0001-") {
        return None;
    }
    DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%:z")
        .map(|d| d.with_timezone(&Utc))
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").ok().map(|n| n.and_utc()))
}

/// `file:///Users/x/ku%CC%88ltu%CC%88r` → `/Users/x/kültür`
fn uri_to_path(uri: &str) -> String {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let s = String::from_utf8_lossy(&out).to_string();
    // Windows: /C:/x → C:/x
    if s.len() > 2 && s.as_bytes()[0] == b'/' && s.as_bytes()[2] == b':' { s[1..].to_string() } else { s }
}

impl Antigravity {
    /// (veri dizini, köken etiketi)
    fn dbs(&self) -> Vec<(PathBuf, &'static str)> {
        [("antigravity", "desktop"), ("antigravity-cli", "cli")]
            .into_iter()
            .map(|(d, o)| (self.gemini_dir.join(d).join("conversation_summaries.db"), o))
            .filter(|(p, _)| p.is_file())
            .collect()
    }

    /// Yerel dil sunucusundan kullanıcı durumu.
    fn user_status(&self) -> Result<Value> {
        let dir = self.gemini_dir.join("antigravity").join("daemon");
        let hub = std::fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("hub_"))
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .ok_or_else(|| anyhow!("Antigravity çalışmıyor (yerel servis bulunamadı)"))?;
        let h: Value = serde_json::from_str(&std::fs::read_to_string(hub.path())?)?;
        if let Some(pid) = h["pid"].as_u64() {
            if !super::pid_alive(pid as u32) {
                anyhow::bail!("Antigravity çalışmıyor; kota uygulama açıkken okunur");
            }
        }
        let port = h["httpPort"].as_u64().ok_or_else(|| anyhow!("port yok"))?;
        let csrf = h["csrfToken"].as_str().unwrap_or_default();
        let url = format!("http://127.0.0.1:{port}/exa.language_server_pb.LanguageServerService/GetUserStatus");
        let body = serde_json::json!({"metadata": {"ideName": "antigravity", "extensionName": "antigravity", "locale": "en"}});
        let resp: Value = ureq::post(&url)
            .timeout(std::time::Duration::from_secs(3))
            .set("Content-Type", "application/json")
            .set("Connect-Protocol-Version", "1")
            .set("X-Codeium-Csrf-Token", csrf)
            .send_json(body)
            .map_err(|e| anyhow!("Antigravity yerel servisi yanıt vermedi: {e}"))?
            .into_json()?;
        Ok(resp)
    }
}

impl Provider for Antigravity {
    fn id(&self) -> &'static str {
        "antigravity"
    }
    fn name(&self) -> &'static str {
        "Antigravity"
    }
    fn detect(&self) -> bool {
        !self.dbs().is_empty()
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        let v = self.user_status().ok()?;
        let u = &v["userStatus"];
        let s = |x: &Value| x.as_str().filter(|t| !t.is_empty()).map(String::from);
        let ps = &u["planStatus"];
        let mut details = vec![];
        for (k, label) in [("availablePromptCredits", "Prompt kredisi"), ("availableFlowCredits", "Flow kredisi")] {
            if let Some(n) = ps[k].as_i64() {
                details.push((label.into(), format!("{n} kaldı")));
            }
        }
        Some(crate::model::AccountInfo {
            email: s(&u["email"]),
            name: s(&u["name"]),
            plan: s(&u["userTier"]["name"]).or(s(&ps["planInfo"]["planName"])),
            auth: Some("Google girişi".into()),
            details,
            ..Default::default()
        })
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        let v = self.user_status()?;
        let us = &v["userStatus"];
        let account = us["email"].as_str().or_else(|| us["name"].as_str()).map(String::from);
        let now = Utc::now();
        let mut out = vec![];
        let configs = us["cascadeModelConfigData"]["clientModelConfigs"].as_array().cloned().unwrap_or_default();
        // Aynı kotayı paylaşan modelleri (aynı oran + sıfırlanma) tek satırda topla.
        let mut seen: Vec<(String, String)> = vec![];
        for c in configs {
            let q = &c["quotaInfo"];
            if !q.is_object() {
                continue;
            }
            let remaining = q["remainingFraction"].as_f64().unwrap_or(0.0); // alan yoksa kota bitmiş demektir
            let reset = q["resetTime"].as_str().unwrap_or("").to_string();
            // "Claude Opus 5.5 (High)" → "Claude Opus 5.5"
            let label = c["label"].as_str().unwrap_or("model").split(" (").next().unwrap_or("model").trim().to_string();
            let sig = (format!("{remaining:.4}"), reset.clone());
            if let Some(i) = seen.iter().position(|s| *s == sig) {
                let w: &mut LimitWindow = &mut out[i];
                if let Some(l) = &mut w.label {
                    if !l.split(", ").any(|x| x == label) {
                        l.push_str(", ");
                        l.push_str(&label);
                    }
                }
                continue;
            }
            seen.push(sig);
            let resets_at = DateTime::parse_from_rfc3339(&reset).ok().map(|d| d.with_timezone(&Utc));
            let left = resets_at.map(|r| r - now);
            out.push(LimitWindow {
                provider: "antigravity".into(),
                account: account.clone(),
                kind: match left {
                    Some(d) if d <= Duration::hours(5) => WindowKind::FiveHour,
                    Some(d) if d <= Duration::days(7) && d > Duration::days(1) => WindowKind::Weekly,
                    _ => WindowKind::Other,
                },
                label: Some(label),
                used_percent: Some(((1.0 - remaining) * 100.0).clamp(0.0, 100.0)),
                tokens_used: None,
                resets_at,
                source: "antigravity-local".into(),
                observed_at: now,
            });
        }
        if out.is_empty() {
            anyhow::bail!("Antigravity kota bilgisi döndürmedi");
        }
        Ok(out)
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        let mut out = vec![];
        for (path, origin) in self.dbs() {
            let Some(c) = open_ro(&path) else { continue };
            let mut st = c.prepare(
                "SELECT conversation_id, title, status, workspace_uris, last_modified_time, not_fully_idle, killed
                 FROM conversation_summaries WHERE nesting_depth = 0 ORDER BY last_modified_time DESC LIMIT 200",
            )?;
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5).unwrap_or(0),
                    r.get::<_, i64>(6).unwrap_or(0),
                ))
            })?;
            for (id, title, status, ws, modified, busy, killed) in rows.flatten() {
                let last = parse_dt(&modified);
                if last.is_none_or(|l| l < since) {
                    continue;
                }
                let cwd = serde_json::from_str::<Vec<String>>(&ws).ok().and_then(|v| v.into_iter().next()).map(|u| uri_to_path(&u));
                out.push(SessionInfo {
                    provider: "antigravity".into(),
                    id,
                    title: (!title.is_empty()).then_some(title),
                    cwd,
                    origin: Some(origin.into()),
                    model: None,
                    started_at: None,
                    last_activity: last,
                    active: killed == 0 && (busy == 1 || status.ends_with("RUNNING")),
                });
            }
        }
        Ok(out)
    }

    fn token_events(&self, _since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        Ok(vec![])
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        for (path, _) in self.dbs() {
            let Some(c) = open_ro(&path) else { continue };
            let Ok(mut st) = c.prepare("SELECT c13, c14 FROM conversations_fts_content WHERE c0 = ?1 ORDER BY CAST(c1 AS INTEGER)") else {
                continue;
            };
            let rows: Vec<(Option<String>, Option<String>)> =
                st.query_map([session_id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
            if rows.is_empty() {
                continue;
            }
            let mut out = vec![];
            for (user, agent) in rows {
                for (role, t) in [("user", user), ("assistant", agent)] {
                    if let Some(t) = t.filter(|t| !t.trim().is_empty()) {
                        out.push(Message { role: role.into(), text: clip(&t, 4000), ts: None });
                    }
                }
            }
            return Ok(out);
        }
        anyhow::bail!("Antigravity sohbet metni bulunamadı: {session_id}")
    }

    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String> {
        argv("agy", Some("-i"), prompt)
    }
}
