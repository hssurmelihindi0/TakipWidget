//! Codex CLI + Codex Desktop adaptörü.
//!
//! Kaynak: `$CODEX_HOME/sessions/**/rollout-*.jsonl` (varsayılan `~/.codex`).
//! `event_msg` / `token_count` olayları `rate_limits.primary|secondary` içinde kesin yüzde ve
//! sıfırlanma zamanı taşır; `session_meta` oturum + hesap bilgisini verir.

use super::{parse_ts, recent_jsonl, u, Provider};
use super::{argv, clip};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub struct Codex {
    pub home: PathBuf,
}

impl Default for Codex {
    fn default() -> Self {
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
        Self { home }
    }
}

/// Bir rollout dosyasından çıkarılan özet.
#[derive(Default)]
struct Rollout {
    id: Option<String>,
    account: Option<String>,
    cwd: Option<String>,
    origin: Option<String>,
    model: Option<String>,
    started: Option<DateTime<Utc>>,
    last_rate: Option<(DateTime<Utc>, Value)>,
    events: Vec<TokenEvent>,
}

fn read_rollout(path: &Path, want_events: bool) -> Rollout {
    let mut r = Rollout::default();
    let Ok(f) = std::fs::File::open(path) else { return r };
    let mut last_total = Value::Null;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        // Hızlı ön eleme: büyük satırları JSON'a çevirmeden geç.
        let interesting = line.contains("\"session_meta\"")
            || line.contains("\"token_count\"")
            || line.contains("\"turn_context\"");
        if !interesting {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let ts = parse_ts(&v["timestamp"]);
        let p = &v["payload"];
        match v["type"].as_str() {
            Some("session_meta") => {
                r.id = p["id"].as_str().map(String::from);
                r.account = p["creator_account_id"].as_str().map(String::from);
                r.cwd = p["cwd"].as_str().map(String::from);
                r.origin = p["originator"].as_str().map(String::from);
                r.started = parse_ts(&p["timestamp"]).or(ts);
            }
            Some("turn_context") => r.model = p["model"].as_str().map(String::from),
            Some("event_msg") if p["type"] == "token_count" => {
                let Some(ts) = ts else { continue };
                if p["rate_limits"].is_object() {
                    r.last_rate = Some((ts, p["rate_limits"].clone()));
                }
                let last = &p["info"]["last_token_usage"];
                // Toplam değişmediyse aynı çağrı yeniden yazılmıştır.
                let total = &p["info"]["total_token_usage"];
                let repeated = total.is_object() && *total == last_total;
                if total.is_object() {
                    last_total = total.clone();
                }
                if want_events && last.is_object() && !repeated {
                    let cached = u(last, "cached_input_tokens");
                    r.events.push(TokenEvent {
                        provider: "codex".into(),
                        key: format!("{}@{}", r.id.as_deref().unwrap_or("?"), ts.timestamp_millis()),
                        session_id: r.id.clone(),
                        model: r.model.clone(),
                        cwd: r.cwd.clone(),
                        ts,
                        // OpenAI'da input_tokens cache'i de içerir; ayırıyoruz.
                        input: u(last, "input_tokens").saturating_sub(cached),
                        output: u(last, "output_tokens"),
                        cache_read: cached,
                        cache_write: u(last, "cache_write_input_tokens"),
                        sidechain: false,
                        cache_write_1h: 0,
                        fast: false,
                    });
                }
            }
            _ => {}
        }
    }
    r
}

fn window_from(provider_account: &Option<String>, w: &Value, observed: DateTime<Utc>) -> Option<LimitWindow> {
    let minutes = w["window_minutes"].as_i64()?;
    let resets_at = parse_ts(&w["resets_at"]);
    let mut used = w["used_percent"].as_f64();
    // Pencere sıfırlandıysa son okunan yüzde artık geçersiz.
    if resets_at.is_some_and(|r| r <= Utc::now()) {
        used = Some(0.0);
    }
    Some(LimitWindow {
        label: None,
        provider: "codex".into(),
        account: provider_account.clone(),
        kind: WindowKind::from_minutes(minutes),
        used_percent: used,
        tokens_used: None,
        resets_at: resets_at.filter(|r| *r > Utc::now()),
        source: "codex-log".into(),
        observed_at: observed,
    })
}

impl Codex {
    fn sessions_dir(&self) -> PathBuf {
        self.home.join("sessions")
    }

    fn titles(&self) -> HashMap<String, String> {
        let mut m = HashMap::new();
        if let Ok(s) = std::fs::read_to_string(self.home.join("session_index.jsonl")) {
            for l in s.lines() {
                if let Ok(v) = serde_json::from_str::<Value>(l) {
                    if let (Some(id), Some(t)) = (v["id"].as_str(), v["thread_name"].as_str()) {
                        m.insert(id.to_string(), t.to_string());
                    }
                }
            }
        }
        m
    }
}

impl Provider for Codex {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn name(&self) -> &'static str {
        "Codex"
    }
    fn detect(&self) -> bool {
        self.sessions_dir().is_dir()
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        // Haftalık pencere için son 8 gün yeterli; hesap başına en son kaydı al.
        let since = Utc::now() - Duration::days(8);
        let mut latest: HashMap<Option<String>, (DateTime<Utc>, Value)> = HashMap::new();
        for (path, _) in recent_jsonl(&self.sessions_dir(), since) {
            let r = read_rollout(&path, false);
            if let Some((ts, rate)) = r.last_rate {
                let e = latest.entry(r.account.clone()).or_insert((ts, rate.clone()));
                if ts > e.0 {
                    *e = (ts, rate);
                }
            }
        }
        let mut out = vec![];
        for (account, (ts, rate)) in latest {
            for key in ["primary", "secondary"] {
                if let Some(w) = window_from(&account, &rate[key], ts) {
                    out.push(w);
                }
            }
        }
        Ok(out)
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        // E-posta yalnızca giriş anahtarı dosyasında (auth.json) olduğu için okunmaz; plan ve hesap
        // kimliği oturum kayıtlarından gelir.
        let (path, _) = recent_jsonl(&self.sessions_dir(), Utc::now() - Duration::days(30))
            .into_iter()
            .max_by_key(|(_, t)| *t)?;
        let r = read_rollout(&path, false);
        let rate = r.last_rate.map(|(_, v)| v);
        let mut details = vec![];
        if let Some(c) = rate.as_ref().map(|v| &v["credits"]).filter(|c| c.is_object()) {
            if c["unlimited"].as_bool() == Some(true) {
                details.push(("Kredi".into(), "sınırsız".into()));
            } else if let Some(b) = c["balance"].as_str().map(String::from).or(c["balance"].as_f64().map(|b| b.to_string())).filter(|b| b.trim_start_matches(['0', '.']).len() > 0) {
                details.push(("Kredi bakiyesi".into(), b));
            }
        }
        Some(crate::model::AccountInfo {
            plan: rate
                .as_ref()
                .and_then(|v| v["plan_type"].as_str())
                .map(|p| p[..1].to_uppercase() + &p[1..]),
            auth: Some(if rate.is_some() { "ChatGPT girişi".into() } else { "API anahtarı / bilinmiyor".into() }),
            account_id: r.account.map(|a| a.chars().take(8).collect()),
            details,
            ..Default::default()
        })
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        let titles = self.titles();
        let active_cutoff = Utc::now() - Duration::minutes(10);
        Ok(recent_jsonl(&self.sessions_dir(), since)
            .into_iter()
            .map(|(path, m)| {
                let r = read_rollout(&path, false);
                let id = r.id.clone().unwrap_or_else(|| path.file_stem().unwrap().to_string_lossy().into());
                SessionInfo {
                    provider: "codex".into(),
                    title: titles.get(&id).cloned(),
                    id,
                    cwd: r.cwd,
                    origin: r.origin,
                    model: r.model,
                    started_at: r.started,
                    last_activity: Some(m),
                    active: m >= active_cutoff,
                }
            })
            .collect())
    }

    fn token_events(&self, since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        Ok(recent_jsonl(&self.sessions_dir(), since)
            .into_iter()
            .flat_map(|(p, _)| read_rollout(&p, true).events)
            .filter(|e| e.ts >= since)
            .collect())
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        // Dosya adı: rollout-<zaman>-<oturum id>.jsonl
        let Some(path) = walkdir::WalkDir::new(self.sessions_dir())
            .into_iter()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().contains(session_id))
            .map(|e| e.into_path())
        else {
            anyhow::bail!("oturum dosyası bulunamadı: {session_id}");
        };
        let mut out = vec![];
        for line in BufReader::new(std::fs::File::open(path)?).lines().map_while(Result::ok) {
            if !line.contains("\"response_item\"") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let p = &v["payload"];
            if p["type"] != "message" {
                continue;
            }
            let role = match p["role"].as_str() {
                Some("user") => "user",
                Some("assistant") => "assistant",
                _ => continue,
            };
            let text = p["content"]
                .as_array()
                .map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            let t = text.trim_start();
            // Ortam/talimat enjeksiyonlarını atla.
            if t.is_empty() || t.starts_with('<') || t.starts_with("# AGENTS.md") {
                continue;
            }
            out.push(Message { role: role.into(), text: clip(&text, 4000), ts: parse_ts(&v["timestamp"]) });
        }
        Ok(out)
    }

    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String> {
        argv("codex", None, prompt)
    }
}
