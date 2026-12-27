//! OpenCode adaptörü.
//!
//! Kaynak: `$XDG_DATA_HOME/opencode/storage/` (varsayılan `~/.local/share/opencode/storage`):
//!   session/<proje>/<ses_id>.json   { id, title, directory, time: {created, updated} }
//!   message/<ses_id>/<msg_id>.json  { role, modelID, providerID, time: {created}, tokens: {input, output, reasoning, cache: {read, write}} }
//!   part/<msg_id>/<part_id>.json    { type: "text", text }
//! OpenCode birçok sağlayıcıyı kullandığı için tek bir plan kotası yoktur; son 5 saat ve 7 gün
//! token toplamı gösterilir.
//!
//!
//! Yeni sürümler (2026) aynı veriyi `opencode/opencode.db` SQLite dosyasında tutar:
//!   session_v2(id, directory, title, model, time_created, time_updated ms)
//!   session_message(id, session_id, type: user|assistant|..., seq, time_created, data JSON)
//!     assistant.data = { model: {id, providerID}, content: [{type: text, text}], tokens: {input, output, reasoning, cache: {read, write}} }
//!     user.data      = { text }
//! Veritabanı varsa o okunur (salt-okunur), yoksa eski JSON dizini.

use super::{argv, clip, mtime, parse_ts, u, Provider};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct OpenCode {
    /// `.../opencode`
    pub dir: PathBuf,
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Bir dizindeki `.json` dosyaları (değişme zamanı `since` sonrası olanlar).
fn json_files(dir: &Path, since: DateTime<Utc>, depth: usize) -> Vec<(PathBuf, DateTime<Utc>)> {
    walkdir::WalkDir::new(dir)
        .max_depth(depth)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let m = mtime(e.path())?;
            (m >= since).then(|| (e.into_path(), m))
        })
        .collect()
}

fn ms(t: DateTime<Utc>) -> i64 {
    t.timestamp_millis().max(0)
}
fn from_ms(x: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(x)
}

impl OpenCode {
    fn storage(&self) -> PathBuf {
        self.dir.join("storage")
    }

    fn db(&self) -> Option<rusqlite::Connection> {
        let p = self.dir.join("opencode.db");
        if !p.is_file() {
            return None;
        }
        rusqlite::Connection::open_with_flags(
            p,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()
    }

    fn db_events(&self, c: &rusqlite::Connection, since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        let mut st = c.prepare(
            "SELECT m.id, m.session_id, m.time_created, m.data, s.directory
             FROM session_message m JOIN session_v2 s ON s.id = m.session_id
             WHERE m.type = 'assistant' AND m.time_created >= ?1 ORDER BY m.time_created",
        )?;
        let rows = st.query_map([ms(since)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?))
        })?;
        let mut out = vec![];
        for row in rows.flatten() {
            let (id, sid, created, data, dir) = row;
            let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
            let t = &v["tokens"];
            if !t.is_object() {
                continue;
            }
            let model = match (v["model"]["providerID"].as_str(), v["model"]["id"].as_str()) {
                (Some(p), Some(m)) => Some(format!("{p}/{m}")),
                (_, m) => m.map(String::from),
            };
            out.push(TokenEvent {
                provider: "opencode".into(),
                key: id,
                session_id: Some(sid),
                model,
                cwd: dir,
                ts: from_ms(created).unwrap_or_else(Utc::now),
                input: u(t, "input"),
                output: u(t, "output") + u(t, "reasoning"),
                cache_read: u(&t["cache"], "read"),
                cache_write: u(&t["cache"], "write"),
                sidechain: false,
                cache_write_1h: 0,
                fast: false,
            });
        }
        Ok(out)
    }

    fn events(&self, since: DateTime<Utc>) -> Vec<TokenEvent> {
        if let Some(c) = self.db() {
            return self.db_events(&c, since).unwrap_or_default();
        }
        let mut out = vec![];
        for (p, _) in json_files(&self.storage().join("message"), since, 2) {
            let Some(v) = read_json(&p) else { continue };
            let t = &v["tokens"];
            if v["role"] != "assistant" || !t.is_object() {
                continue;
            }
            let Some(ts) = parse_ts(&v["time"]["created"]) else { continue };
            if ts < since {
                continue;
            }
            let model = match (v["providerID"].as_str(), v["modelID"].as_str()) {
                (Some(p), Some(m)) => Some(format!("{p}/{m}")),
                (None, Some(m)) => Some(m.into()),
                _ => None,
            };
            out.push(TokenEvent {
                provider: "opencode".into(),
                key: v["id"].as_str().unwrap_or_default().to_string(),
                session_id: v["sessionID"].as_str().map(String::from),
                model,
                cwd: v["path"]["cwd"].as_str().map(String::from),
                ts,
                input: u(t, "input"),
                output: u(t, "output") + u(t, "reasoning"),
                cache_read: u(&t["cache"], "read"),
                cache_write: u(&t["cache"], "write"),
                sidechain: false,
                cache_write_1h: 0,
                fast: false,
            });
        }
        out.sort_by_key(|e| e.ts);
        out
    }
}

impl Provider for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn name(&self) -> &'static str {
        "OpenCode"
    }
    fn detect(&self) -> bool {
        self.storage().is_dir() || self.dir.join("opencode.db").is_file()
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        // OpenCode birden çok sağlayıcıya bağlanır; son 30 günde kullanılanları göster.
        let ev = self.events(Utc::now() - Duration::days(30));
        let mut provs: Vec<String> = ev
            .iter()
            .filter_map(|e| e.model.as_deref().and_then(|m| m.split('/').next()).map(String::from))
            .collect();
        provs.sort();
        provs.dedup();
        (!provs.is_empty()).then(|| crate::model::AccountInfo {
            auth: Some("Sağlayıcı anahtarları".into()),
            details: vec![("Kullanılan sağlayıcılar".into(), provs.join(", "))],
            ..Default::default()
        })
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        let now = Utc::now();
        let ev = self.events(now - Duration::days(7));
        let sum = |from: DateTime<Utc>| ev.iter().filter(|e| e.ts >= from).map(|e| e.total()).sum::<u64>();
        Ok([(WindowKind::FiveHour, Duration::hours(5)), (WindowKind::Weekly, Duration::days(7))]
            .into_iter()
            .map(|(kind, d)| LimitWindow {
                label: None,
                provider: "opencode".into(),
                account: None,
                kind,
                used_percent: None,
                tokens_used: Some(sum(now - d)),
                resets_at: None,
                source: "opencode-log".into(),
                observed_at: now,
            })
            .collect())
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        let cutoff = Utc::now() - Duration::minutes(10);
        if let Some(c) = self.db() {
            let mut st = c.prepare(
                "SELECT id, title, directory, model, time_created, time_updated FROM session_v2
                 WHERE time_updated >= ?1 AND parent_id IS NULL AND time_archived IS NULL
                 ORDER BY time_updated DESC",
            )?;
            let rows = st.query_map([ms(since)], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?;
            return Ok(rows
                .flatten()
                .map(|(id, title, dir, model, created, updated)| {
                    let last = from_ms(updated);
                    SessionInfo {
                        provider: "opencode".into(),
                        id,
                        title,
                        cwd: dir,
                        origin: Some("opencode".into()),
                        model: model
                            .and_then(|m| serde_json::from_str::<Value>(&m).ok())
                            .and_then(|m| m["id"].as_str().map(String::from)),
                        started_at: from_ms(created),
                        last_activity: last,
                        active: last.is_some_and(|l| l >= cutoff),
                    }
                })
                .collect());
        }
        Ok(json_files(&self.storage().join("session"), since, 3)
            .into_iter()
            .filter_map(|(p, m)| {
                let v = read_json(&p)?;
                let id = v["id"].as_str()?.to_string();
                let updated = parse_ts(&v["time"]["updated"]).unwrap_or(m);
                Some(SessionInfo {
                    provider: "opencode".into(),
                    id,
                    title: v["title"].as_str().map(String::from),
                    cwd: v["directory"].as_str().map(String::from),
                    origin: Some("opencode".into()),
                    model: None,
                    started_at: parse_ts(&v["time"]["created"]),
                    last_activity: Some(updated),
                    active: updated >= cutoff,
                })
            })
            .collect())
    }

    fn token_events(&self, since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        Ok(self.events(since))
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        if let Some(c) = self.db() {
            let mut st = c.prepare(
                "SELECT type, time_created, data FROM session_message
                 WHERE session_id = ?1 AND type IN ('user','assistant') ORDER BY seq",
            )?;
            let rows = st.query_map([session_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
            return Ok(rows
                .flatten()
                .filter_map(|(role, created, data)| {
                    let v: Value = serde_json::from_str(&data).ok()?;
                    let text = match v["text"].as_str() {
                        Some(t) => t.to_string(),
                        None => v["content"]
                            .as_array()?
                            .iter()
                            .filter(|b| b["type"] == "text")
                            .filter_map(|b| b["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    };
                    (!text.trim().is_empty()).then(|| Message { role, text: clip(&text, 4000), ts: from_ms(created) })
                })
                .collect());
        }
        let mut msgs: Vec<(DateTime<Utc>, String, String)> = vec![];
        for (p, _) in json_files(&self.storage().join("message").join(session_id), DateTime::<Utc>::MIN_UTC, 1) {
            let Some(v) = read_json(&p) else { continue };
            let (Some(id), Some(role)) = (v["id"].as_str(), v["role"].as_str()) else { continue };
            let ts = parse_ts(&v["time"]["created"]).unwrap_or(DateTime::<Utc>::MIN_UTC);
            let mut parts: Vec<(String, String)> = json_files(&self.storage().join("part").join(id), DateTime::<Utc>::MIN_UTC, 1)
                .into_iter()
                .filter_map(|(pp, _)| {
                    let pv = read_json(&pp)?;
                    (pv["type"] == "text").then(|| (pv["id"].as_str().unwrap_or("").to_string(), pv["text"].as_str().unwrap_or("").to_string()))
                })
                .collect();
            parts.sort();
            let text = parts.into_iter().map(|x| x.1).collect::<Vec<_>>().join("\n");
            if !text.trim().is_empty() {
                msgs.push((ts, role.to_string(), text));
            }
        }
        msgs.sort_by_key(|m| m.0);
        Ok(msgs
            .into_iter()
            .map(|(ts, role, text)| Message { role, text: clip(&text, 4000), ts: Some(ts) })
            .collect())
    }

    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String> {
        argv("opencode", Some("--prompt"), prompt)
    }
}
