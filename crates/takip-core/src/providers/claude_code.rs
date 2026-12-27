//! Claude Code (CLI + Claude Desktop "Code" sekmesi) adaptörü.
//!
//! - Token kullanımı: `$CLAUDE_CONFIG_DIR/projects/**/*.jsonl` içindeki `message.usage`.
//! - Canlı oturumlar: `$CLAUDE_CONFIG_DIR/sessions/<pid>.json` (pid yaşıyorsa aktif).
//! - Kesin yüzde: Claude Code statusline kancasının yazdığı `~/.takip/claude-statusline.json`
//!   (`rate_limits` alanı). Yoksa 5 saatlik blok ve sıfırlanma zamanı loglardan tahmin edilir.

use super::{parse_ts, pid_alive, recent_jsonl, u, Provider};
use super::{argv, clip};
use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent, WindowKind};
use crate::profiles::Profile;
use anyhow::Result;
use chrono::{DateTime, Duration, DurationRound, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

pub struct ClaudeCode {
    pub home: PathBuf,
    pub statusline_file: PathBuf,
    /// Claude Desktop'un plan kullanım geçmişi (yalnızca varsayılan profil için).
    pub plan_history: Option<PathBuf>,
    /// Hesap bilgisinin durduğu `.claude.json` (giriş anahtarı içermez; anahtar sistem anahtarlığında).
    pub account_file: PathBuf,
}

/// Claude Desktop veri dizini: mac `~/Library/Application Support/Claude`,
/// Windows `%APPDATA%/Claude`, Linux `~/.config/Claude`.
fn desktop_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Claude")).filter(|d| d.is_dir())
}

/// `claude` komutu: PATH'te yoksa Claude Desktop'un gömülü kopyası.
pub fn claude_bin() -> String {
    if crate::launch::find_in_path("claude").is_some() {
        return "claude".into();
    }
    let Some(base) = desktop_dir().map(|d| d.join("claude-code")) else { return "claude".into() };
    let name = if cfg!(windows) { "claude.exe" } else { "claude" };
    // claude-code/<sürüm>/<hash>/claude.app/Contents/MacOS/claude → 6 seviye
    walkdir::WalkDir::new(base)
        .max_depth(8)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.file_name() == name)
        .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
        .map(|e| e.path().to_string_lossy().to_string())
        .unwrap_or_else(|| "claude".into())
}

impl ClaudeCode {
    pub fn new(home: PathBuf, profile: &Profile) -> Self {
        // Statusline kancası profil başına ayrı dosyaya yazar.
        let file = if profile.is_default() {
            "claude-statusline.json".to_string()
        } else {
            format!("claude-statusline-{}.json", profile.name)
        };
        let plan_history = profile
            .is_default()
            .then(|| desktop_dir().map(|d| d.join("plan-usage-history.json")))
            .flatten()
            .filter(|p| p.is_file());
        let account_file = if profile.is_default() && std::env::var_os("CLAUDE_CONFIG_DIR").is_none() {
            dirs::home_dir().unwrap_or_default().join(".claude.json")
        } else {
            home.join(".claude.json")
        };
        Self { home, statusline_file: crate::data_dir().join(file), plan_history, account_file }
    }
}

/// `message.content` → düz metin (araç çağrıları ve sonuçları atlanır).
fn content_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

const BLOCK: i64 = 5; // saat

impl ClaudeCode {
    fn read_events(&self, since: DateTime<Utc>) -> Vec<TokenEvent> {
        let mut seen = HashSet::new();
        let mut out = vec![];
        for (path, _) in recent_jsonl(&self.home.join("projects"), since) {
            let Ok(f) = std::fs::File::open(&path) else { continue };
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                if !line.contains("\"usage\"") {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let msg = &v["message"];
                let usage = &msg["usage"];
                let Some(ts) = parse_ts(&v["timestamp"]) else { continue };
                if ts < since || !usage.is_object() {
                    continue;
                }
                // Aynı yanıt birden çok satıra (içerik bloğu başına) yazılabilir.
                let key = format!(
                    "{}:{}",
                    msg["id"].as_str().unwrap_or(""),
                    v["requestId"].as_str().unwrap_or(v["uuid"].as_str().unwrap_or(""))
                );
                if !seen.insert(key.clone()) {
                    continue;
                }
                out.push(TokenEvent {
                    provider: "claude_code".into(),
                    key,
                    session_id: v["sessionId"].as_str().map(String::from),
                    model: msg["model"].as_str().map(String::from),
                    cwd: v["cwd"].as_str().map(String::from),
                    ts,
                    input: u(usage, "input_tokens"),
                    output: u(usage, "output_tokens"),
                    cache_read: u(usage, "cache_read_input_tokens"),
                    cache_write: u(usage, "cache_creation_input_tokens"),
                    sidechain: v["isSidechain"] == true,
                    cache_write_1h: u(&usage["cache_creation"], "ephemeral_1h_input_tokens"),
                    fast: usage["speed"] == "fast",
                });
            }
        }
        out.sort_by_key(|e| e.ts);
        out
    }

    /// Claude Desktop'un yazdığı plan kullanımı: `samples[] {t: ms, org, u: {fh: 5 saat %, sd: 7 gün %}}`.
    /// Son örnek kullanılır; 5 saatlik değer 5 saatten, haftalık değer 7 günden eskiyse yok sayılır.
    fn desktop_windows(&self) -> Vec<LimitWindow> {
        let Some(p) = &self.plan_history else { return vec![] };
        let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(p).unwrap_or_default()) else { return vec![] };
        let Some(samples) = v["samples"].as_array() else { return vec![] };
        let now = Utc::now();
        let mut out = vec![];
        for (key, kind, max_age) in [("fh", WindowKind::FiveHour, Duration::hours(5)), ("sd", WindowKind::Weekly, Duration::days(7))] {
            let latest = samples.iter().rev().find(|s| s["u"][key].is_number());
            let Some(s) = latest else { continue };
            let Some(t) = parse_ts(&s["t"]) else { continue };
            if now - t > max_age {
                continue;
            }
            out.push(LimitWindow {
                label: None,
                provider: "claude_code".into(),
                account: s["org"].as_str().map(|o| o.chars().take(8).collect()),
                kind,
                used_percent: s["u"][key].as_f64(),
                tokens_used: None,
                resets_at: None,
                source: "claude-desktop".into(),
                observed_at: t,
            });
        }
        out
    }

    /// Statusline kancasından gelen kesin yüzdeler (son 15 dk içinde yazıldıysa).
    fn statusline_windows(&self) -> Vec<LimitWindow> {
        let Ok(s) = std::fs::read_to_string(&self.statusline_file) else { return vec![] };
        let Ok(v) = serde_json::from_str::<Value>(&s) else { return vec![] };
        let observed = super::mtime(&self.statusline_file).unwrap_or_else(Utc::now);
        if Utc::now() - observed > Duration::minutes(15) {
            return vec![];
        }
        let rl = &v["rate_limits"];
        let mut out = vec![];
        for (key, kind) in [("five_hour", WindowKind::FiveHour), ("seven_day", WindowKind::Weekly)] {
            let w = &rl[key];
            let pct = w["used_percentage"].as_f64().or_else(|| w["utilization"].as_f64());
            if let Some(pct) = pct {
                out.push(LimitWindow {
                    label: None,
                    provider: "claude_code".into(),
                    account: None,
                    kind,
                    used_percent: Some(pct),
                    tokens_used: None,
                    resets_at: parse_ts(&w["resets_at"]),
                    source: "claude-statusline".into(),
                    observed_at: observed,
                });
            }
        }
        out
    }
}

/// ccusage ile aynı mantık: blok ilk mesajın saat başında başlar, 5 saat sürer;
/// 5 saatten uzun boşluk yeni blok açar.
pub fn current_block(events: &[TokenEvent], now: DateTime<Utc>) -> Option<(DateTime<Utc>, u64)> {
    let mut start: Option<DateTime<Utc>> = None;
    let mut last: Option<DateTime<Utc>> = None;
    let mut tokens = 0u64;
    for e in events {
        let new_block = match (start, last) {
            (Some(s), Some(l)) => e.ts >= s + Duration::hours(BLOCK) || e.ts - l >= Duration::hours(BLOCK),
            _ => true,
        };
        if new_block {
            start = Some(e.ts.duration_trunc(Duration::hours(1)).unwrap_or(e.ts));
            tokens = 0;
        }
        tokens += e.total();
        last = Some(e.ts);
    }
    let s = start?;
    (now < s + Duration::hours(BLOCK)).then_some((s, tokens))
}

impl Provider for ClaudeCode {
    fn id(&self) -> &'static str {
        "claude_code"
    }
    fn name(&self) -> &'static str {
        "Claude Code"
    }
    fn detect(&self) -> bool {
        self.home.join("projects").is_dir()
    }

    fn usage(&self) -> Result<Vec<LimitWindow>> {
        // Kesin yüzde kaynakları: statusline kancası (sıfırlanma zamanıyla) > Claude Desktop örneği.
        let mut exact = self.statusline_windows();
        for w in self.desktop_windows() {
            match exact.iter_mut().find(|e| e.kind == w.kind) {
                Some(e) if e.observed_at >= w.observed_at => {}
                Some(e) => {
                    e.used_percent = w.used_percent;
                    e.observed_at = w.observed_at;
                }
                None => exact.push(w),
            }
        }
        let now = Utc::now();
        let events = self.read_events(now - Duration::days(7));
        let mut out = vec![];

        let five = exact.iter().find(|w| w.kind == WindowKind::FiveHour).cloned();
        let block = current_block(&events, now);
        out.push(LimitWindow {
            label: None,
            provider: "claude_code".into(),
            account: None,
            kind: WindowKind::FiveHour,
            used_percent: five.as_ref().and_then(|w| w.used_percent),
            tokens_used: Some(block.map(|b| b.1).unwrap_or(0)),
            resets_at: five
                .as_ref()
                .and_then(|w| w.resets_at)
                .or(block.map(|b| b.0 + Duration::hours(BLOCK))),
            source: five.as_ref().map(|w| w.source.clone()).unwrap_or_else(|| "claude-log-estimate".into()),
            observed_at: now,
        });

        let week = exact.iter().find(|w| w.kind == WindowKind::Weekly).cloned();
        out.push(LimitWindow {
            label: None,
            provider: "claude_code".into(),
            account: None,
            kind: WindowKind::Weekly,
            used_percent: week.as_ref().and_then(|w| w.used_percent),
            tokens_used: Some(events.iter().map(|e| e.total()).sum()),
            resets_at: week.as_ref().and_then(|w| w.resets_at),
            source: week.as_ref().map(|w| w.source.clone()).unwrap_or_else(|| "claude-log-estimate".into()),
            observed_at: now,
        });
        Ok(out)
    }

    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>> {
        // 1) Canlı süreç kayıtları
        let mut live: HashMap<String, SessionInfo> = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(self.home.join("sessions")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_none_or(|x| x != "json") {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap_or_default()) else {
                    continue;
                };
                let (Some(pid), Some(id)) = (v["pid"].as_u64(), v["sessionId"].as_str()) else { continue };
                if !pid_alive(pid as u32) {
                    continue;
                }
                live.insert(
                    id.to_string(),
                    SessionInfo {
                        provider: "claude_code".into(),
                        id: id.to_string(),
                        title: v["name"].as_str().map(String::from),
                        cwd: v["cwd"].as_str().map(String::from),
                        origin: v["entrypoint"].as_str().map(String::from),
                        model: None,
                        started_at: parse_ts(&v["startedAt"]),
                        last_activity: None,
                        active: true,
                    },
                );
            }
        }
        // 2) Son dönem transcript dosyaları
        let mut out = vec![];
        for (path, m) in recent_jsonl(&self.home.join("projects"), since) {
            // Alt ajan (subagent) dosyalarını ayrı oturum sayma.
            if path.components().any(|c| c.as_os_str() == "subagents") {
                continue;
            }
            let id = path.file_stem().unwrap().to_string_lossy().to_string();
            let mut s = live.remove(&id).unwrap_or_else(|| SessionInfo {
                provider: "claude_code".into(),
                id: id.clone(),
                title: None,
                cwd: None,
                origin: None,
                model: None,
                started_at: None,
                last_activity: None,
                active: false,
            });
            s.last_activity = Some(m);
            if s.cwd.is_none() {
                s.cwd = first_field(&path, "cwd");
            }
            out.push(s);
        }
        out.extend(live.into_values());
        Ok(out)
    }

    fn token_events(&self, since: DateTime<Utc>) -> Result<Vec<TokenEvent>> {
        Ok(self.read_events(since))
    }

    fn transcript(&self, session_id: &str) -> Result<Vec<Message>> {
        let name = format!("{session_id}.jsonl");
        let Some(path) = walkdir::WalkDir::new(self.home.join("projects"))
            .into_iter()
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy() == name)
            .map(|e| e.into_path())
        else {
            anyhow::bail!("oturum dosyası bulunamadı: {session_id}");
        };
        let f = std::fs::File::open(path)?;
        let mut out = vec![];
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let role = match v["type"].as_str() {
                Some("user") => "user",
                Some("assistant") => "assistant",
                _ => continue,
            };
            if v["isMeta"] == true || v["isSidechain"] == true {
                continue;
            }
            let text = content_text(&v["message"]["content"]);
            // Sistem/komut enjeksiyonlarını atla.
            if text.trim().is_empty() || text.starts_with("<command-") || text.starts_with("<local-command") || text.starts_with("<system-reminder>") {
                continue;
            }
            out.push(Message { role: role.into(), text: clip(&text, 4000), ts: parse_ts(&v["timestamp"]) });
        }
        Ok(out)
    }

    fn account(&self) -> Option<crate::model::AccountInfo> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&self.account_file).ok()?).ok()?;
        let a = &v["oauthAccount"];
        let s = |k: &str| a[k].as_str().filter(|x| !x.is_empty()).map(String::from);
        if !a.is_object() {
            // OAuth hesabı yoksa API anahtarıyla kullanılıyor olabilir.
            return v["primaryApiKey"].is_string().then(|| crate::model::AccountInfo { auth: Some("API anahtarı".into()), ..Default::default() });
        }
        let plan = match (s("organizationType").as_deref(), s("seatTier")) {
            (Some("claude_max"), _) => Some("Max".to_string()),
            (Some("claude_pro"), _) => Some("Pro".to_string()),
            (Some("claude_team"), t) => Some(match t.as_deref().map(|t| t.trim_start_matches("team_")) {
                Some("standard") => "Team (Standart koltuk)".to_string(),
                Some("premium") => "Team (Premium koltuk)".to_string(),
                _ => "Team".to_string(),
            }),
            (Some("claude_enterprise"), _) => Some("Enterprise".to_string()),
            (Some(o), _) => Some(o.trim_start_matches("claude_").to_string()),
            _ => None,
        };
        let mut details = vec![];
        // Yalnızca anlamlı kademeleri göster (ör. "default_claude_max_20x" → "max 20x").
        if let Some(t) = s("userRateLimitTier").or(s("organizationRateLimitTier")).filter(|t| t.contains("max") || t.ends_with('x')) {
            details.push(("Sınır kademesi".into(), t.replace("default_claude_", "").replace('_', " ")));
        }
        if a["hasExtraUsageEnabled"].as_bool() == Some(true) {
            details.push(("Ek kullanım".into(), "açık".into()));
        }
        Some(crate::model::AccountInfo {
            email: s("emailAddress"),
            name: s("displayName").or(s("fullName")),
            plan,
            org: s("organizationName"),
            auth: Some(match s("billingType") {
                Some(b) if b.contains("subscription") => "Claude aboneliği".into(),
                Some(b) if b.contains("api") || b.contains("console") => "Console (API) hesabı".into(),
                _ => "Claude girişi".into(),
            }),
            account_id: s("accountUuid").map(|u| u.chars().take(8).collect()),
            details,
            note: None,
        })
    }

    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String> {
        argv(&claude_bin(), None, prompt)
    }
}

fn first_field(path: &std::path::Path, key: &str) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    BufReader::new(f).lines().map_while(Result::ok).take(20).find_map(|l| {
        serde_json::from_str::<Value>(&l).ok()?[key].as_str().map(String::from)
    })
}
