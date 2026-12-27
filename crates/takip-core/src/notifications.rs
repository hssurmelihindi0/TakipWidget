//! Masaüstü bildirimlerinin karar motoru (dosya / ağ / saat erişimi yok; yalnız `run` depoya yazar).
//!
//! - `evaluate`: pencereler, öneriler, hatırlatmalar + gönderilmiş kaydı -> gösterilecek bildirimler.
//! - `deliver`: her bildirimin geçtiği tek kapı (genel kapalı, sessiz saat, dakikalık hız sınırı).
//!
//! Sessiz saatte kaçanlar düşürülmez, saat bitince tek özet olur: gece tükenen kota ya da otomatik
//! devir sessizce kaybolmasın, sabah da bildirim yağmuru olmasın.

use crate::advice::{Advice, Kind, Severity};
use crate::autohandoff::is_stale;
use crate::model::{LimitWindow, ProviderStatus, Snapshot, WindowKind};
use crate::reminder::{human, Reminder};
use crate::settings::{NotificationSettings, QuietHours};
use crate::store::Store;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Dakikada en fazla bu kadar bildirim.
pub const MAX_PER_MINUTE: usize = 3;
const HELD_MAX: usize = 50;
const CONTEXT_MAX: usize = 500;
/// Sıfırlanma zamanı okumalar arasında bu kadar oynayabilir; aynı dönem sayılır.
const SAME_PERIOD_MINUTES: i64 = 15;
/// Sıfırlanma zamanı bilinmeyen pencere, eşiğin bu kadar altına inince yenilenmiş sayılır.
const DROP_MARGIN: f64 = 5.0;

/// Bildirime tıklanınca açılacak sekme.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    Usage,
    Advice,
    Devices,
}

impl Tab {
    pub fn id(self) -> i32 {
        match self {
            Self::Usage => 1,
            Self::Advice => 2,
            Self::Devices => 3,
        }
    }
    pub fn from_id(id: i32) -> Self {
        match id {
            2 => Self::Advice,
            3 => Self::Devices,
            _ => Self::Usage,
        }
    }
    /// Arayüzdeki sekme adı.
    pub fn name(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Advice => "advice",
            Self::Devices => "devices",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub tab: Tab,
}

impl Notice {
    pub fn new(title: impl Into<String>, body: impl Into<String>, tab: Tab) -> Self {
        Self { title: title.into(), body: body.into(), tab }
    }
}

/// Bildirimin masaüstüne ulaştırılma yolu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// tauri-plugin-notification (paketlenmiş uygulama; kendi bundle kimliğiyle).
    Plugin,
    /// `osascript display notification` (Script Editor adına).
    Osascript,
}

/// macOS geliştirme sürümünde eklenti bildirimi "com.apple.Terminal" adına yollar; Terminal
/// Bildirim Merkezi'ne kayıtlı değilse stili "Yok" olur ve bildirim sessizce düşer (show() yine Ok).
/// Bu yüzden orada osascript kullanılır.
pub fn route(macos: bool, dev: bool) -> Route {
    if macos && dev {
        Route::Osascript
    } else {
        Route::Plugin
    }
}

fn applescript_str(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `osascript -e` ile çalıştırılacak betik; metin AppleScript dizgesi olarak kaçışlanır.
pub fn osascript_script(n: &Notice) -> String {
    format!("display notification {} with title {}", applescript_str(&n.body), applescript_str(&n.title))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct WindowRecord {
    name: String,
    resets_at: Option<DateTime<Utc>>,
    /// Bu dönemde bildirilen eşikler.
    fired: Vec<u8>,
    /// Bu dönemin sıfırlandığı işlendi.
    done: bool,
}

/// Kalıcı kayıt: uygulama yeniden başlayınca aynı bildirim tekrar gelmez.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct State {
    windows: BTreeMap<String, WindowRecord>,
    context: Vec<String>,
    held: Vec<Notice>,
    sent: Vec<DateTime<Utc>>,
}

/// `local_minute`: yerel saatle gece yarısından bu yana dakika. Aralık gece yarısını aşabilir.
pub fn is_quiet(q: &QuietHours, local_minute: u32) -> bool {
    let (s, e, m) = (q.start_minute, q.end_minute, local_minute);
    q.enabled && if s <= e { m >= s && m < e } else { m >= s || m < e }
}

fn summary(items: &[Notice]) -> Notice {
    let mut body = items.iter().take(4).map(|n| n.title.as_str()).collect::<Vec<_>>().join("; ");
    if items.len() > 4 {
        body.push_str(&format!("; ve {} tane daha", items.len() - 4));
    }
    let tab = if items.iter().all(|n| n.tab == items[0].tab) { items[0].tab } else { Tab::Usage };
    Notice::new(format!("{} bildirim", items.len()), body, tab)
}

fn hold(st: &mut State, new: Vec<Notice>) {
    st.held.extend(new);
    let n = st.held.len();
    if n > HELD_MAX {
        st.held.drain(..n - HELD_MAX);
    }
}

pub fn deliver(mut new: Vec<Notice>, cfg: &NotificationSettings, st: &mut State, now: DateTime<Utc>, local_minute: u32) -> Vec<Notice> {
    if !cfg.enabled {
        st.held.clear();
        return vec![];
    }
    // Saat geri alınırsa kayıt sonsuza dek kalmasın.
    st.sent.retain(|t| *t <= now && now - *t < Duration::minutes(1));
    let free = MAX_PER_MINUTE.saturating_sub(st.sent.len());
    if is_quiet(&cfg.quiet, local_minute) || free == 0 {
        hold(st, new);
        return vec![];
    }
    let out = if !st.held.is_empty() {
        let mut all = std::mem::take(&mut st.held);
        all.append(&mut new);
        if all.len() == 1 {
            all
        } else {
            vec![summary(&all)]
        }
    } else if new.len() > free {
        let rest = new.split_off(free - 1);
        new.push(summary(&rest));
        new
    } else {
        new
    };
    st.sent.extend(out.iter().map(|_| now));
    out
}

fn window_key(profile: &str, w: &LimitWindow) -> String {
    format!("{profile}|{}|{}", w.kind.as_str(), w.label.as_deref().unwrap_or(""))
}

fn window_name(p: &ProviderStatus, w: &LimitWindow) -> String {
    let account = if p.profile_label == "varsayılan" { p.name.clone() } else { format!("{} · {}", p.name, p.profile_label) };
    let kind = match w.kind {
        WindowKind::FiveHour => "5 saatlik kota",
        WindowKind::Weekly => "haftalık kota",
        WindowKind::Daily => "günlük kota",
        WindowKind::Other => "kota",
    };
    match &w.label {
        Some(l) => format!("{account}: {kind} ({l})"),
        None => format!("{account}: {kind}"),
    }
}

fn reset_notice(name: &str) -> Notice {
    Notice::new(format!("{name} yenilendi"), "Kota penceresi sıfırlandı; yeniden kullanabilirsin.", Tab::Usage)
}

fn quota(snap: &Snapshot, cfg: &NotificationSettings, st: &mut State, now: DateTime<Utc>, out: &mut Vec<Notice>) {
    let mut levels: Vec<u8> = cfg.threshold_percents.iter().copied().filter(|p| (1..=100).contains(p)).collect();
    levels.sort_unstable();
    levels.dedup();

    // Zamanı gelen sıfırlanmalar: araç boşta olsa (ölçüm bayat ya da pencere listede yok) da bildirilir.
    for r in st.windows.values_mut() {
        if !r.done && !r.fired.is_empty() && r.resets_at.is_some_and(|t| t <= now) {
            r.done = true;
            if cfg.reset {
                out.push(reset_notice(&r.name));
            }
        }
    }
    st.windows.retain(|_, r| r.resets_at.is_none_or(|t| now - t < Duration::days(8)));

    let Some(&lowest) = levels.first() else { return };
    for p in &snap.providers {
        for w in &p.windows {
            let Some(used) = w.used_percent else { continue };
            // Bayat, tahmini ya da süresi geçmiş ölçüm "veri yok".
            if is_stale(w, now) || w.source.ends_with("estimate") || w.resets_at.is_some_and(|t| t <= now) {
                continue;
            }
            let key = window_key(&p.profile_id, w);
            let name = window_name(p, w);
            let r = st.windows.entry(key).or_default();
            r.name = name.clone();
            let new_period = match (r.resets_at, w.resets_at) {
                (Some(a), Some(b)) => (b - a).num_minutes().abs() > SAME_PERIOD_MINUTES,
                _ => false,
            };
            let dropped = w.resets_at.is_none() && !r.fired.is_empty() && used < lowest as f64 - DROP_MARGIN;
            if new_period || dropped {
                // Erken sıfırlanma: süresi dolmadan yeni dönem başladı.
                if !r.done && !r.fired.is_empty() && used < lowest as f64 && cfg.reset {
                    out.push(reset_notice(&name));
                }
                r.fired.clear();
                r.done = false;
            }
            if w.resets_at.is_some() {
                r.resets_at = w.resets_at;
            }
            if r.done {
                continue;
            }
            let crossed: Vec<u8> = levels.iter().copied().filter(|l| used >= *l as f64 && !r.fired.contains(l)).collect();
            let Some(&top) = crossed.last() else { continue };
            // Birden çok eşik birden aşıldıysa tek bildirim.
            r.fired.extend(crossed);
            if cfg.thresholds {
                let reset = match w.resets_at {
                    Some(t) => format!(" Sıfırlanmaya {} var.", human((t - now).num_minutes())),
                    None => String::new(),
                };
                out.push(Notice::new(format!("{name} %{used:.0}"), format!("%{top} eşiği aşıldı.{reset}"), Tab::Usage));
            }
        }
    }
}

/// Bağlam kuralı uyarı düzeyine geçen aktif oturumlar, oturum başına bir kez.
fn context(snap: &Snapshot, advice: &[Advice], st: &mut State, out: &mut Vec<Notice>) {
    for a in advice.iter().filter(|a| a.kind == Kind::ContextFull && a.severity == Severity::Warn) {
        let Some(s) = &a.session_ref else { continue };
        let active = snap
            .providers
            .iter()
            .filter(|p| p.profile_id == s.profile_id)
            .any(|p| p.sessions.iter().any(|x| x.id == s.id && x.active));
        if !active || st.context.contains(&a.id) {
            continue;
        }
        st.context.push(a.id.clone());
        out.push(Notice::new(a.title.clone(), a.detail.clone(), Tab::Advice));
    }
    let n = st.context.len();
    if n > CONTEXT_MAX {
        st.context.drain(..n - CONTEXT_MAX);
    }
}

/// `reminders`: `reminder::evaluate` çıktısı (dönem başına bir kez olması orada sağlanır).
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    snap: &Snapshot,
    advice: &[Advice],
    reminders: &[Reminder],
    cfg: &NotificationSettings,
    st: &mut State,
    now: DateTime<Utc>,
    local_minute: u32,
) -> Vec<Notice> {
    let mut new = vec![];
    quota(snap, cfg, st, now, &mut new);
    if cfg.context {
        context(snap, advice, st, &mut new);
    }
    if cfg.unused {
        new.extend(reminders.iter().map(|r| Notice::new(r.title.clone(), r.body.clone(), Tab::Advice)));
    }
    deliver(new, cfg, st, now, local_minute)
}

const STATE_KEY: &str = "notifications:state";
static LOCK: Mutex<()> = Mutex::new(());

/// Kaydı okur, `f`'yi çalıştırır ve sonucu göstermeden önce kaydı yazar.
pub fn run(store: &Store, f: impl FnOnce(&mut State) -> Vec<Notice>) -> Vec<Notice> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut st: State = store.meta_get(STATE_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let out = f(&mut st);
    match serde_json::to_string(&st).map_err(anyhow::Error::from).and_then(|s| store.meta_set(STATE_KEY, &s)) {
        Ok(()) => out,
        // Kayıt yazılamadıysa her yenilemede tekrar etmesin.
        Err(e) => {
            eprintln!("bildirim kaydı: {e}");
            vec![]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::advice::SessionRef;
    use crate::model::SessionInfo;

    #[test]
    fn macos_dev_uses_osascript_not_the_terminal_impersonating_plugin() {
        assert_eq!(route(true, true), Route::Osascript);
        assert_eq!(route(true, false), Route::Plugin);
        assert_eq!(route(false, true), Route::Plugin);
    }

    #[test]
    fn osascript_script_escapes_quotes_backslashes_and_newlines() {
        let n = Notice::new("Ka\"ta", "a\\b\nc \" end", Tab::Usage);
        assert_eq!(osascript_script(&n), r#"display notification "a\\b c \" end" with title "Ka\"ta""#);
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-27T12:00:00Z").unwrap().with_timezone(&Utc)
    }

    fn snap(used: f64, reset: Option<DateTime<Utc>>, observed: DateTime<Utc>) -> Snapshot {
        Snapshot {
            device: "t".into(),
            taken_at: observed,
            providers: vec![ProviderStatus {
                id: "codex".into(),
                name: "Codex".into(),
                profile_id: "codex:default".into(),
                profile_label: "varsayılan".into(),
                installed: true,
                account: None,
                windows: vec![LimitWindow {
                    provider: "codex".into(),
                    account: None,
                    kind: WindowKind::FiveHour,
                    label: None,
                    used_percent: Some(used),
                    tokens_used: None,
                    resets_at: reset,
                    source: "codex-log".into(),
                    observed_at: observed,
                }],
                sessions: vec![SessionInfo {
                    provider: "codex".into(),
                    id: "s1".into(),
                    title: None,
                    cwd: None,
                    origin: None,
                    model: None,
                    started_at: None,
                    last_activity: None,
                    active: true,
                }],
                error: None,
            }],
        }
    }

    fn run_at(st: &mut State, used: f64, reset_h: i64, mins: i64) -> Vec<Notice> {
        let now = t0() + Duration::minutes(mins);
        let s = snap(used, Some(t0() + Duration::hours(reset_h)), now);
        evaluate(&s, &[], &[], &NotificationSettings::default(), st, now, 720)
    }

    fn notices(n: usize) -> Vec<Notice> {
        (0..n).map(|i| Notice::new(format!("n{i}"), "", Tab::Usage)).collect()
    }

    #[test]
    fn thresholds_once_per_period() {
        let mut st = State::default();
        assert!(run_at(&mut st, 79.0, 3, 0).is_empty());
        let a = run_at(&mut st, 81.0, 3, 1);
        assert_eq!(a.len(), 1);
        assert!(a[0].title.contains("%81") && a[0].body.contains("%80"), "{a:?}");
        assert!(run_at(&mut st, 85.0, 3, 2).is_empty());
        assert!(run_at(&mut st, 96.0, 3, 3)[0].body.contains("%95"));
        assert!(run_at(&mut st, 99.0, 3, 4).is_empty());
        // İki eşik birden: tek bildirim.
        assert_eq!(run_at(&mut State::default(), 99.0, 3, 0).len(), 1);
    }

    #[test]
    fn jittering_reset_time_is_same_period_and_new_period_fires_again() {
        let mut st = State::default();
        let reset = t0() + Duration::hours(3);
        let cfg = NotificationSettings::default();
        let mut go = |r: DateTime<Utc>, mins: i64| {
            let now = t0() + Duration::minutes(mins);
            evaluate(&snap(85.0, Some(r), now), &[], &[], &cfg, &mut st, now, 720).len()
        };
        assert_eq!(go(reset, 0), 1);
        assert_eq!(go(reset + Duration::seconds(90), 2), 0);
        assert_eq!(go(reset + Duration::hours(5), 4), 1);
    }

    #[test]
    fn restart_does_not_repeat() {
        let dir = std::env::temp_dir().join(format!("takip-ntf-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(run(&store, |st| run_at(st, 81.0, 3, 0)).len(), 1);
        }
        let store = Store::open(&path).unwrap();
        assert!(run(&store, |st| run_at(st, 82.0, 3, 2)).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reset_is_announced_once_only_after_a_threshold() {
        let mut st = State::default();
        run_at(&mut st, 85.0, 1, 0);
        // Araç boşta: ölçüm bayat ve eski değerde, ama sıfırlanma zamanı geçti.
        let now = t0() + Duration::minutes(61);
        let old = snap(85.0, Some(t0() + Duration::hours(1)), t0());
        let cfg = NotificationSettings::default();
        let out = evaluate(&old, &[], &[], &cfg, &mut st, now, 720);
        assert_eq!(out.len(), 1);
        assert!(out[0].title.contains("yenilendi"));
        assert!(evaluate(&old, &[], &[], &cfg, &mut st, now + Duration::minutes(2), 720).is_empty());
        assert!(run_at(&mut st, 5.0, 6, 70).is_empty());
        // Eşiği geçmemiş pencere sessizce sıfırlanır.
        let mut quiet = State::default();
        run_at(&mut quiet, 50.0, 1, 0);
        assert!(run_at(&mut quiet, 2.0, 6, 61).is_empty());
        // Erken sıfırlanma.
        let mut early = State::default();
        run_at(&mut early, 85.0, 3, 0);
        assert!(run_at(&mut early, 1.0, 8, 5)[0].title.contains("yenilendi"));
    }

    #[test]
    fn stale_measurement_does_not_fire() {
        let now = t0();
        let s = snap(99.0, Some(now + Duration::hours(1)), now - Duration::minutes(11));
        assert!(evaluate(&s, &[], &[], &NotificationSettings::default(), &mut State::default(), now, 720).is_empty());
    }

    #[test]
    fn context_warn_once_per_session() {
        let a = Advice {
            id: "context:codex:default:s1:warn".into(),
            kind: Kind::ContextFull,
            severity: Severity::Warn,
            title: "Yeni sohbet aç".into(),
            detail: "dolu".into(),
            session_ref: Some(SessionRef { provider: "codex".into(), id: "s1".into(), profile_id: "codex:default".into() }),
            action: None,
        };
        let s = snap(1.0, None, t0());
        let cfg = NotificationSettings::default();
        let mut st = State::default();
        let advice = [a];
        assert_eq!(evaluate(&s, &advice, &[], &cfg, &mut st, t0(), 720).len(), 1);
        assert!(evaluate(&s, &advice, &[], &cfg, &mut st, t0(), 720).is_empty());
    }

    #[test]
    fn quiet_hours_cross_midnight_and_end_with_summary() {
        let q = QuietHours { enabled: true, start_minute: 23 * 60, end_minute: 8 * 60 };
        for (m, want) in [(22 * 60 + 59, false), (23 * 60, true), (0, true), (7 * 60 + 59, true), (8 * 60, false)] {
            assert_eq!(is_quiet(&q, m), want, "{m}");
        }
        let cfg = NotificationSettings { quiet: q, ..Default::default() };
        let mut st = State::default();
        assert!(deliver(notices(2), &cfg, &mut st, t0(), 23 * 60 + 30).is_empty());
        assert!(deliver(notices(1), &cfg, &mut st, t0(), 60).is_empty());
        let out = deliver(vec![], &cfg, &mut st, t0(), 8 * 60);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "3 bildirim");
        assert!(deliver(vec![], &cfg, &mut st, t0(), 8 * 60 + 1).is_empty());
    }

    #[test]
    fn rate_limit_summarises_overflow_and_disabled_drops() {
        let cfg = NotificationSettings::default();
        let mut st = State::default();
        let out = deliver(notices(6), &cfg, &mut st, t0(), 720);
        assert_eq!(out.len(), MAX_PER_MINUTE);
        assert_eq!(out[2].title, "4 bildirim");
        assert!(deliver(notices(2), &cfg, &mut st, t0() + Duration::seconds(30), 720).is_empty());
        let later = deliver(vec![], &cfg, &mut st, t0() + Duration::seconds(61), 720);
        assert_eq!((later.len(), later[0].title.as_str()), (1, "2 bildirim"));
        let off = NotificationSettings { enabled: false, ..Default::default() };
        assert!(deliver(notices(1), &off, &mut st, t0(), 720).is_empty());
    }
}
