//! "Öneriler": oturumlar, token olayları ve kota pencerelerinden eyleme dönüştürülebilir öneriler.
//!
//! Saf kural motoru (dosya / ağ erişimi yok); veriyi `crate::collect_advice` toplar.

use crate::model::{LimitWindow, ProviderStatus, SessionInfo, TokenEvent, WindowKind};
use crate::reminder::Reminder;
use crate::settings::Settings;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::HashMap;

/// Bir profilin verisi. `events`: o profilin token olayları.
pub struct Input<'a> {
    pub status: &'a ProviderStatus,
    pub events: Vec<TokenEvent>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ContextFull,
    HeavySession,
    QuotaBurn,
    UnusedQuota,
}

/// Sıralama: `Warn` önce gelsin diye ilk sırada.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warn,
    Info,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Aynı klasörde yeni sohbet aç.
    NewChat,
    /// Oturumu başka araca / hesaba devret.
    Handoff,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SessionRef {
    pub provider: String,
    pub id: String,
    pub profile_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Advice {
    /// "Gizle" için kararlı kimlik.
    pub id: String,
    pub kind: Kind,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub session_ref: Option<SessionRef>,
    pub action: Option<Action>,
}

/// Modelin yaklaşık bağlam penceresi (token). Bilinmeyende 200k.
pub fn context_window(model: Option<&str>) -> u64 {
    let m = model.unwrap_or("").to_lowercase();
    if m.contains("[1m]") || m.contains("gemini") {
        1_000_000
    } else if m.contains("gpt-5") {
        272_000
    } else {
        200_000
    }
}

fn fmt_tok(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else {
        format!("{}K", n / 1000)
    }
}

fn human(d: Duration) -> String {
    let m = d.num_minutes().max(0);
    if m >= 1440 {
        format!("{} gün {} saat", m / 1440, (m % 1440) / 60)
    } else if m >= 60 {
        format!("{} saat {} dk", m / 60, m % 60)
    } else {
        format!("{m} dk")
    }
}

fn session_name(s: Option<&SessionInfo>, id: &str) -> String {
    let name = s.and_then(|s| s.title.clone()).or_else(|| {
        // Başlık yoksa proje klasörünün adı.
        s.and_then(|s| s.cwd.as_deref()).and_then(|c| c.rsplit(['/', '\\']).find(|p| !p.is_empty()).map(String::from))
    });
    let short: String = id.chars().take(8).collect();
    match name {
        Some(n) if n.chars().count() > 48 => format!("{}…", n.chars().take(48).collect::<String>()),
        Some(n) => n,
        None => short,
    }
}

fn profile_name(st: &ProviderStatus) -> String {
    if st.profile_label == "varsayılan" {
        st.name.clone()
    } else {
        format!("{} · {}", st.name, st.profile_label)
    }
}

fn session_ref(st: &ProviderStatus, id: &str) -> SessionRef {
    SessionRef { provider: st.id.clone(), id: id.into(), profile_id: st.profile_id.clone() }
}

/// Kural 1: son model çağrısının bağlamı pencerenin eşiğini geçtiyse.
/// Bağlam token'ı olmayan oturumlar (ör. Antigravity, web) atlanır.
fn context_rule(input: &Input, settings: &Settings, out: &mut Vec<Advice>) {
    let st = input.status;
    let cfg = &settings.advice;
    for s in &st.sessions {
        let mut last: Option<(&TokenEvent, u64)> = None;
        let mut peak = 0;
        for e in input.events.iter().filter(|e| !e.sidechain && e.session_id.as_deref() == Some(&s.id)) {
            let ctx = e.input + e.cache_read + e.cache_write;
            if ctx == 0 {
                continue;
            }
            peak = peak.max(ctx);
            if last.is_none_or(|(l, _)| e.ts >= l.ts) {
                last = Some((e, ctx));
            }
        }
        let Some((e, ctx)) = last else { continue };
        let mut window = context_window(e.model.as_deref().or(s.model.as_deref()));
        // Pencereden büyük bir çağrı görüldüyse model geniş (1M) bağlamla çalışıyor.
        if peak > window {
            window = 1_000_000;
        }
        let pct = ctx as f64 * 100.0 / window as f64;
        if pct < cfg.context_info_percent {
            continue;
        }
        let severity = if pct >= cfg.context_warn_percent { Severity::Warn } else { Severity::Info };
        out.push(Advice {
            // Uyarı düzeyine çıkınca gizlenen öneri yeniden görünsün.
            id: format!("context:{}:{}:{}", st.profile_id, s.id, if severity == Severity::Warn { "warn" } else { "info" }),
            kind: Kind::ContextFull,
            severity,
            title: format!("Yeni sohbet aç: {}", session_name(Some(s), &s.id)),
            detail: format!(
                "{}: bağlam yaklaşık %{:.0} dolu ({} / {}). Her mesaj bu kadar token'ı yeniden gönderiyor.",
                profile_name(st),
                pct.min(100.0),
                fmt_tok(ctx),
                fmt_tok(window)
            ),
            session_ref: Some(session_ref(st, &s.id)),
            action: Some(Action::NewChat),
        });
    }
}

/// Pay kuralı küçük toplamlarda gürültü yapmasın.
const SHARE_MIN_TOKENS: u64 = 1_000_000;
const HEAVY_MAX: usize = 3;

/// Kural 2: son 24 saatte en çok token harcayan sohbetler.
fn heavy_rule(inputs: &[Input], settings: &Settings, now: DateTime<Utc>, out: &mut Vec<Advice>) {
    let cfg = &settings.advice;
    let since = now - Duration::hours(24);
    let mut sums: HashMap<(usize, &str), u64> = HashMap::new();
    let mut total = 0u64;
    for (i, input) in inputs.iter().enumerate() {
        for e in input.events.iter().filter(|e| e.ts >= since) {
            total += e.total();
            if let Some(id) = e.session_id.as_deref() {
                *sums.entry((i, id)).or_default() += e.total();
            }
        }
    }
    let count = sums.len();
    let mut list: Vec<_> = sums.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for ((i, id), tokens) in list.into_iter().take(HEAVY_MAX) {
        let share = tokens as f64 * 100.0 / total.max(1) as f64;
        let big = tokens >= cfg.heavy_session_tokens;
        // Tek sohbet varken "toplamın %100'ü" bir şey söylemez.
        let dominant = count > 1 && tokens >= SHARE_MIN_TOKENS && share > cfg.heavy_session_share_percent;
        if !big && !dominant {
            continue;
        }
        let st = inputs[i].status;
        let s = st.sessions.iter().find(|s| s.id == id);
        out.push(Advice {
            id: format!("heavy:{}:{}:{}", st.profile_id, id, now.format("%Y-%m-%d")),
            kind: Kind::HeavySession,
            severity: if big && dominant { Severity::Warn } else { Severity::Info },
            title: format!("Çok token harcıyor: {}", session_name(s, id)),
            detail: format!(
                "{}: son 24 saatte {} token (toplamın %{:.0}'i, önbellek dahil). İşi küçük sohbetlere bölmeyi düşün.",
                profile_name(st),
                fmt_tok(tokens),
                share
            ),
            session_ref: s.map(|_| session_ref(st, id)),
            action: s.map(|_| Action::NewChat),
        });
    }
}

fn window_length(kind: WindowKind) -> Option<Duration> {
    match kind {
        WindowKind::FiveHour => Some(Duration::hours(5)),
        WindowKind::Weekly => Some(Duration::days(7)),
        WindowKind::Daily => Some(Duration::days(1)),
        WindowKind::Other => None,
    }
}

/// Pencere başından bu yana ortalama hızla kota ne zaman biter? Sıfırlanmadan önce bitmiyorsa `None`.
/// Dönüş: (ölçüm anından bitişe kalan süre, sıfırlanmaya kalan süre), ikisi de `now`'a göre.
fn exhaustion(w: &LimitWindow, now: DateTime<Utc>) -> Option<(Duration, Duration)> {
    if w.source.ends_with("estimate") {
        return None;
    }
    let (used, reset, len) = (w.used_percent?, w.resets_at?, window_length(w.kind)?);
    let left = reset - now;
    let elapsed = len - (reset - w.observed_at);
    // Pencerenin başında ve az kullanımda hız güvenilmez.
    if left <= Duration::zero() || elapsed < len / 10 || used < 20.0 {
        return None;
    }
    let secs = (100.0 - used).max(0.0) * elapsed.num_seconds() as f64 / used;
    let eta = (w.observed_at + Duration::seconds(secs as i64) - now).max(Duration::zero());
    (eta < left).then_some((eta, left))
}

/// Kural 3: kota sıfırlanmadan bitecekse devir öner.
fn burn_rule(st: &ProviderStatus, now: DateTime<Utc>, out: &mut Vec<Advice>) {
    // Devredilecek oturum: aktif olan, yoksa en son kullanılan.
    let session = st.sessions.iter().max_by_key(|s| (s.active, s.last_activity));
    for w in &st.windows {
        let Some((eta, left)) = exhaustion(w, now) else { continue };
        let used = w.used_percent.unwrap_or_default();
        let kind = match w.kind {
            WindowKind::FiveHour => "5 saatlik",
            WindowKind::Weekly => "haftalık",
            _ => "günlük",
        };
        let label = w.label.as_ref().map(|l| format!(" ({l})")).unwrap_or_default();
        let when = if eta.is_zero() { "tükendi".to_string() } else { format!("yaklaşık {} içinde bitecek", human(eta)) };
        out.push(Advice {
            id: format!(
                "quota:{}:{}:{}:{}",
                st.profile_id,
                w.kind.as_str(),
                w.label.as_deref().unwrap_or(""),
                w.resets_at.map(|r| r.timestamp() / 60).unwrap_or_default()
            ),
            kind: Kind::QuotaBurn,
            severity: if eta < left / 2 { Severity::Warn } else { Severity::Info },
            title: format!("{}: {kind} kota{label} {when}", profile_name(st)),
            detail: format!(
                "%{used:.0} kullanıldı, sıfırlanmaya {} var. İşi başka bir araca ya da hesaba devredebilirsin.",
                human(left)
            ),
            session_ref: session.map(|s| session_ref(st, &s.id)),
            action: session.map(|_| Action::Handoff),
        });
    }
}

/// `reminders`: `reminder::candidates` çıktısı (kural 4; mantık orada).
pub fn evaluate(inputs: &[Input], reminders: &[(String, Reminder)], settings: &Settings, now: DateTime<Utc>) -> Vec<Advice> {
    let mut out = vec![];
    for input in inputs {
        burn_rule(input.status, now, &mut out);
        context_rule(input, settings, &mut out);
    }
    heavy_rule(inputs, settings, now, &mut out);
    out.extend(reminders.iter().map(|(key, r)| Advice {
        id: key.clone(),
        kind: Kind::UnusedQuota,
        severity: Severity::Info,
        title: r.title.clone(),
        detail: r.body.clone(),
        session_ref: None,
        action: None,
    }));
    out.sort_by_key(|a| a.severity);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> SessionInfo {
        SessionInfo {
            provider: "claude_code".into(),
            id: id.into(),
            title: Some(format!("sohbet {id}")),
            cwd: None,
            origin: None,
            model: None,
            started_at: None,
            last_activity: Some(Utc::now()),
            active: true,
        }
    }

    fn status(sessions: &[&str], windows: Vec<LimitWindow>) -> ProviderStatus {
        ProviderStatus {
            id: "claude_code".into(),
            name: "Claude Code".into(),
            profile_id: "claude_code:default".into(),
            profile_label: "varsayılan".into(),
            installed: true,
            account: None,
            windows,
            sessions: sessions.iter().map(|s| session(s)).collect(),
            error: None,
        }
    }

    fn event(id: &str, mins_ago: i64, context: u64, model: &str) -> TokenEvent {
        TokenEvent {
            provider: "claude_code".into(),
            key: format!("{id}-{mins_ago}"),
            session_id: Some(id.into()),
            model: Some(model.into()),
            cwd: None,
            ts: Utc::now() - Duration::minutes(mins_ago),
            input: 0,
            output: 0,
            cache_read: context,
            cache_write: 0,
            sidechain: false,
            cache_write_1h: 0,
            fast: false,
        }
    }

    fn run(st: &ProviderStatus, events: Vec<TokenEvent>) -> Vec<Advice> {
        evaluate(&[Input { status: st, events }], &[], &Settings::default(), Utc::now())
    }

    fn of(a: &[Advice], k: Kind) -> Vec<&Advice> {
        a.iter().filter(|a| a.kind == k).collect()
    }

    #[test]
    fn context_thresholds() {
        let st = status(&["a"], vec![]);
        let ctx = |ev: Vec<TokenEvent>| of(&run(&st, ev), Kind::ContextFull).first().map(|a| a.severity);
        assert_eq!(ctx(vec![event("a", 1, 100_000, "claude-opus")]), None);
        assert_eq!(ctx(vec![event("a", 1, 130_000, "claude-opus")]), Some(Severity::Info));
        assert_eq!(ctx(vec![event("a", 1, 170_000, "bilinmeyen")]), Some(Severity::Warn));
        assert_eq!(ctx(vec![event("a", 1, 170_000, "gemini-3-pro")]), None);
        // Yalnızca son çağrı sayılır (sıkıştırma sonrası küçülür).
        assert_eq!(ctx(vec![event("a", 9, 180_000, "x"), event("a", 1, 30_000, "x")]), None);
        // 200k üstü görüldüyse pencere 1M kabul edilir.
        assert_eq!(ctx(vec![event("a", 1, 300_000, "claude-opus")]), None);
        // Alt ajan çağrısı bağlamı belirlemez; bağlam verisi yoksa kural atlanır.
        let mut side = event("a", 1, 190_000, "x");
        side.sidechain = true;
        assert_eq!(ctx(vec![side]), None);
        let mut only_output = event("a", 1, 0, "x");
        only_output.output = 5_000_000;
        assert_eq!(ctx(vec![only_output]), None);
    }

    #[test]
    fn heavy_sessions() {
        let st = status(&["a", "b", "c"], vec![]);
        // a toplamın %75'i: pay kuralı.
        let out = run(&st, vec![event("a", 5, 3_000_000, "x"), event("b", 5, 1_000_000, "x")]);
        let h = of(&out, Kind::HeavySession);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].session_ref.as_ref().unwrap().id, "a");
        // Mutlak eşik: paylar %33 olsa da üçü de önerilir.
        let ev = ["a", "b", "c"].map(|i| event(i, 5, 25_000_000, "x")).to_vec();
        assert_eq!(of(&run(&st, ev), Kind::HeavySession).len(), 3);
        // Küçük toplam, tek sohbet ve 24 saatten eski olay: öneri yok.
        assert!(of(&run(&st, vec![event("a", 5, 500_000, "x"), event("b", 5, 100, "x")]), Kind::HeavySession).is_empty());
        assert!(of(&run(&st, vec![event("a", 5, 3_000_000, "x")]), Kind::HeavySession).is_empty());
        assert!(of(&run(&st, vec![event("a", 25 * 60, 30_000_000, "x")]), Kind::HeavySession).is_empty());
    }

    fn window(used: f64, mins_left: i64, source: &str) -> LimitWindow {
        let now = Utc::now();
        LimitWindow {
            provider: "claude_code".into(),
            account: None,
            kind: WindowKind::FiveHour,
            label: None,
            used_percent: Some(used),
            tokens_used: None,
            resets_at: Some(now + Duration::minutes(mins_left)),
            source: source.into(),
            observed_at: now,
        }
    }

    #[test]
    fn quota_burning_too_fast() {
        let burn = |w: LimitWindow| {
            let out = run(&status(&["a"], vec![w]), vec![]);
            of(&out, Kind::QuotaBurn).first().map(|a| (a.severity, a.action))
        };
        // 1 saatte %60: kalan 4 saatten çok önce biter.
        assert_eq!(burn(window(60.0, 240, "x")), Some((Severity::Warn, Some(Action::Handoff))));
        // 4 saatte %85: son saatin içinde, sıfırlanmaya yakın biter.
        assert_eq!(burn(window(85.0, 60, "x")), Some((Severity::Info, Some(Action::Handoff))));
        // Yetiyor / tahmini / pencere çok yeni / sıfırlanmış.
        assert_eq!(burn(window(40.0, 60, "x")), None);
        assert_eq!(burn(window(60.0, 240, "log-estimate")), None);
        assert_eq!(burn(window(30.0, 290, "x")), None);
        assert_eq!(burn(window(90.0, -5, "x")), None);
    }

    #[test]
    fn unused_quota_comes_from_reminder() {
        let snap = crate::model::Snapshot {
            device: "t".into(),
            taken_at: Utc::now(),
            providers: vec![status(&[], vec![window(10.0, 30, "x")])],
        };
        let settings = Settings::default();
        let rem = crate::reminder::candidates(&snap, &settings);
        let inputs = [Input { status: &snap.providers[0], events: vec![] }];
        let out = evaluate(&inputs, &rem, &settings, Utc::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, Kind::UnusedQuota);
        assert_eq!(out[0].id, rem[0].0);
    }
}
