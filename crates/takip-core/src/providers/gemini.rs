//! Gemini CLI adaptörü.
//!
//! Kaynak: `~/.gemini/tmp/<proje>/chats/session-*.json` (sohbet kayıtları:
//! `sessionId`, `startTime`, `lastUpdated`, `messages[] {type: user|gemini, content, tokens, model}`).
//! Gemini planlarında kota günlük istek sayısıdır ve Pasifik saatiyle gece yarısı sıfırlanır.
//! Yüzde için limit Ayarlar'dan girilir (plana göre değişir).
//!
//! Not: Bu makinede Gemini CLI kurulu değildi; format bilinen sürümlere göre ve toleranslı yazıldı.

use super::{argv, clip, mtime, parse_ts, u, Provider};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use anyhow::Result;
use chrono::{DateTime, Duration, TimeZone, Utc};
use chrono_tz::America::Los_Angeles;
use serde_json::Value;
use std::path::PathBuf;

pub struct Gemini {
    /// `~/.gemini`
    pub dir: PathBuf,
    pub daily_limit: Option<u32>,
}

struct Chat {
    path: PathBuf,
    modified: DateTime<Utc>,
    v: Value,
}

impl Gemini {
    fn chats(&self, since: DateTime<Utc>) -> Vec<Chat> {
        let mut out: Vec<Chat> = walkdir::WalkDir::new(self.dir.join("tmp"))
            .max_depth(4)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                let n = e.file_name().to_string_lossy();
                e.file_type().is_file() && n.starts_with("session-") && n.ends_with(".json")
            })
            .filter_map(|e| {
                let m = mtime(e.path())?;
                if m < since {
                    return None;
                }
                let v = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
                Some(Chat { path: e.into_path(), modified: m, v })
            })
            .collect();
        out.sort_by(|a, b| b.modified.cmp(&a.modified));
        out
    }

    /// `tmp/<proje>/.project_root` varsa gerçek proje dizini.
    fn project_root(chat: &std::path::Path) -> Option<String> {
        let proj = chat.parent()?.parent()?;
        std::fs::read_to_string(proj.join(".project_root")).ok().map(|s| s.trim().to_string())
    }

    fn content_text(c: &Value) -> String {
        match c {
            Value::String(s) => s.clone(),
            Value::Array(a) => a.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        }
    }

    /// Pasifik saatine göre bugünün başlangıcı ve yarının başlangıcı (UTC).
    fn pacific_day() -> (DateTime<Utc>, DateTime<Utc>) {
        let now = Utc::now().with_timezone(&Los_Angeles);
        let start = Los_Angeles
            .from_local_datetime(&now.date_naive().and_hms_opt(0, 0, 0).unwrap())
            .earliest()
            .unwrap()
            .with_timezone(&Utc);
        (start, start + Duration::days(1))
    }
}

impl Provider for Gemini {
    fn id(&self) -> &'static str {
        "gemini"
    }
    fn name(&self) -> &'static str {
        "Gemini CLI"
    }
    fn detect(&self) -> bool {
        self.dir.join("tmp").is_dir()
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(self.dir.join("google_accounts.json")).ok()?).ok()?;
        let email = v["active"].as_str().map(String::from)?;
        Some(crate::model::AccountInfo { email: Some(email), auth: Some("Google girişi".into()), ..Default::default() })
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        let (start, reset) = Self::pacific_day();
        let mut requests = 0u64;
        let mut tokens = 0u64;
        for c in self.chats(start) {
            for m in c.v["messages"].as_array().into_iter().flatten() {
                if m["type"] == "gemini" && parse_ts(&m["timestamp"]).is_some_and(|t| t >= start) {
                    requests += 1;
                    tokens += u(&m["tokens"], "total");
                }
            }
        }
        let pct = self.daily_limit.filter(|l| *l > 0).map(|l| (requests as f64 / l as f64 * 100.0).min(100.0));
        Ok(vec![LimitWindow {
            label: None,
            provider: "gemini".into(),
            account: None,
            kind: WindowKind::Daily,
            used_percent: pct,
            tokens_used: Some(tokens),
            resets_at: Some(reset),
            source: format!("gemini-log ({requests} istek)"),
            observed_at: Utc::now(),
        }])
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        let cutoff = Utc::now() - Duration::minutes(10);
        Ok(self
            .chats(since)
            .into_iter()
            .map(|c| {
                let first_user = c.v["messages"]
                    .as_array()
                    .and_then(|a| a.iter().find(|m| m["type"] == "user"))
                    .map(|m| clip(&Self::content_text(&m["content"]), 60));
                let model = c.v["messages"]
                    .as_array()
                    .and_then(|a| a.iter().rev().find_map(|m| m["model"].as_str()))
                    .map(String::from);
                SessionInfo {
                    provider: "gemini".into(),
                    id: c.v["sessionId"].as_str().map(String::from).unwrap_or_else(|| c.path.file_stem().unwrap().to_string_lossy().into()),
                    title: first_user,
                    cwd: Self::project_root(&c.path),
                    origin: Some("cli".into()),
                    model,
                    started_at: parse_ts(&c.v["startTime"]),
                    last_activity: Some(c.modified),
                    active: c.modified >= cutoff,
                }
            })
            .collect())
    }

    fn token_events(&self, since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        let mut out = vec![];
        for c in self.chats(since) {
            let sid = c.v["sessionId"].as_str().map(String::from);
            let cwd = Self::project_root(&c.path);
            for m in c.v["messages"].as_array().into_iter().flatten() {
                let Some(ts) = parse_ts(&m["timestamp"]) else { continue };
                let t = &m["tokens"];
                if m["type"] != "gemini" || !t.is_object() || ts < since {
                    continue;
                }
                let cached = u(t, "cached");
                out.push(TokenEvent {
                    provider: "gemini".into(),
                    key: format!("{}:{}", sid.as_deref().unwrap_or("?"), m["id"].as_str().unwrap_or(&ts.to_rfc3339())),
                    session_id: sid.clone(),
                    model: m["model"].as_str().map(String::from),
                    cwd: cwd.clone(),
                    ts,
                    input: u(t, "input").saturating_sub(cached),
                    output: u(t, "output") + u(t, "thoughts"),
                    cache_read: cached,
                    cache_write: 0,
                    sidechain: false,
                    cache_write_1h: 0,
                    fast: false,
                });
            }
        }
        Ok(out)
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        let chat = self
            .chats(DateTime::<Utc>::MIN_UTC)
            .into_iter()
            .find(|c| c.v["sessionId"] == session_id || c.path.to_string_lossy().contains(session_id));
        let Some(c) = chat else { anyhow::bail!("oturum bulunamadı: {session_id}") };
        Ok(c.v["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let role = match m["type"].as_str()? {
                    "user" => "user",
                    "gemini" => "assistant",
                    _ => return None,
                };
                let text = Self::content_text(&m["content"]);
                (!text.trim().is_empty()).then(|| Message { role: role.into(), text: clip(&text, 4000), ts: parse_ts(&m["timestamp"]) })
            })
            .collect())
    }

    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String> {
        // -i: ilk mesajı gönderip etkileşimli devam eder.
        argv("gemini", Some("-i"), prompt)
    }
}
