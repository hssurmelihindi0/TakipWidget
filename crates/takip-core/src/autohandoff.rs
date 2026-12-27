//! Kota bitmeden otomatik devir.
//!
//! - `decide`: saf karar motoru (dosya / ağ / saat erişimi yok). Girdi: anlık görüntü (pencereler +
//!   oturumlar), hedef olabilecek profiller, ayarlar, geçmiş kararlar ve `now`.
//! - `run`: kararları SQLite'ta (`auto_handoffs`) önce "talep eder", sonra uygular. Talep satırı
//!   oturum başına tektir (PRIMARY KEY): eşzamanlı iki değerlendirme ya da uygulamanın yeniden
//!   başlaması aynı oturumu ikinci kez devretmez. Devir eylemi dışarıdan verilir (testte sahte).
//!
//! Kaynak oturum / araç hiçbir zaman kapatılmaz; yalnızca hedef açılır.

use crate::model::{LimitWindow, Snapshot, WindowKind};
use crate::settings::{AutoHandoffMode, AutoHandoffSettings};
use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// Hedef olabilecek bir profil. `launchable`: komutu bu cihazda bulunuyor mu (çağıran doldurur).
#[derive(Debug, Clone)]
pub struct TargetInfo {
    pub profile_id: String,
    pub provider: String,
    pub label: String,
    pub launchable: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Devir başladı, sonucu yazılmadı (yarıda kaldıysa böyle kalır; tekrar denenmez).
    Pending,
    /// Öneri gösterildi (suggest kipi).
    Suggested,
    /// Devir başlatıldı (auto kipi).
    HandedOff,
    /// Devir denendi, başarısız; bu oturum tekrar denenmez.
    Failed,
    /// Uygun hedef yok; yalnızca uyarıldı.
    NoTarget,
}

/// Kalıcı karar kaydı (ayarlardaki "devir geçmişi" bunu gösterir).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Decision {
    /// "<profil>|<oturum>"
    pub session_key: String,
    pub at: DateTime<Utc>,
    pub from_profile: String,
    pub from_label: String,
    pub session_id: String,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
    pub window: String,
    pub used_percent: f64,
    /// Tüketim hızına göre tahmini tükenme (dk), hesaplanabildiyse.
    pub eta_minutes: Option<i64>,
    /// Tetikleyen pencerenin sıfırlanma zamanı (ping-pong koruması bunu kullanır).
    pub from_resets_at: Option<DateTime<Utc>>,
    pub to_profile: Option<String>,
    pub to_label: Option<String>,
    /// İnsan okunur neden.
    pub reason: String,
    pub outcome: Outcome,
    /// Başarıda paket yolu, hatada hata metni.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Suggest,
    Handoff,
    /// Uygun hedef yok.
    Warn,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub kind: Kind,
    pub decision: Decision,
}

impl Plan {
    /// Kayıt anahtarı: uyarı ayrı tutulur ki sonradan hedef boşalınca oturum yine devredilebilsin.
    pub fn claim_key(&self) -> String {
        match self.kind {
            Kind::Warn => format!("{}#warn", self.decision.session_key),
            _ => self.decision.session_key.clone(),
        }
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

/// Bu kadar eski ölçüm "veri yok" sayılır: tetiklemez, hedefi tükenmiş de göstermez.
pub const STALE_AFTER_MINUTES: i64 = 10;

pub fn is_stale(w: &LimitWindow, now: DateTime<Utc>) -> bool {
    now - w.observed_at > Duration::minutes(STALE_AFTER_MINUTES)
}

/// Pencere başından beri ortalama hızla %100'e kalan süre (`now`'a göre). Hız güvenilmezse ya da
/// ölçüm bayatsa `None`.
pub fn eta(w: &LimitWindow, now: DateTime<Utc>) -> Option<Duration> {
    if is_stale(w, now) {
        return None;
    }
    let used = w.used_percent?;
    if used >= 100.0 {
        return Some(Duration::zero());
    }
    let (reset, len) = (w.resets_at?, window_length(w.kind)?);
    let elapsed = len - (reset - w.observed_at);
    if used < 20.0 || elapsed <= Duration::minutes(5) {
        return None;
    }
    let secs = (100.0 - used) * elapsed.num_seconds() as f64 / used;
    Some((w.observed_at + Duration::seconds(secs as i64) - now).max(Duration::zero()))
}

/// Pencere baskı altında mı? Dönüş: (kullanım, tahmini tükenme, neden).
/// Tahmini (log'dan kestirilen) değerler tetiklemez; pencere tükenmeden sıfırlanacaksa da tetiklemez.
fn pressure(w: &LimitWindow, cfg: &AutoHandoffSettings, now: DateTime<Utc>) -> Option<(f64, Option<Duration>, String)> {
    if w.source.ends_with("estimate") || is_stale(w, now) {
        return None;
    }
    let used = w.used_percent?;
    let e = eta(w, now);
    let horizon = Duration::minutes(cfg.minutes_left as i64);
    let by_pct = used >= cfg.threshold_percent;
    let by_time = e.is_some_and(|e| e <= horizon);
    if !by_pct && !by_time {
        return None;
    }
    if let Some(reset) = w.resets_at {
        let left = reset - now;
        // Sıfırlanma tükenmeden önce (hız bilinmiyorsa eşik süresi içinde) geliyorsa bekle.
        if left <= Duration::zero() || left <= e.unwrap_or(horizon) {
            return None;
        }
    }
    let reason = match (by_pct, e) {
        (true, _) if used >= 100.0 => format!("%{used:.0} kullanıldı (tükendi)"),
        (true, Some(e)) => format!("%{used:.0} kullanıldı ≥ eşik %{:.0}; ~{} dk içinde bitecek", cfg.threshold_percent, e.num_minutes()),
        (true, None) => format!("%{used:.0} kullanıldı ≥ eşik %{:.0}", cfg.threshold_percent),
        (false, Some(e)) => format!("%{used:.0} kullanıldı; bu hızla ~{} dk içinde bitecek (≤ {} dk)", e.num_minutes(), cfg.minutes_left),
        (false, None) => unreachable!(),
    };
    Some((used, e, reason))
}

/// Profil devir kaynağı olmuş ve tetikleyen penceresi henüz sıfırlanmamış mı? (ping-pong koruması)
fn cooling(profile: &str, history: &[Decision], now: DateTime<Utc>) -> bool {
    history.iter().any(|d| {
        d.from_profile == profile
            && matches!(d.outcome, Outcome::HandedOff | Outcome::Pending | Outcome::Suggested)
            && d.from_resets_at.map(|r| r > now).unwrap_or(d.at + Duration::hours(5) > now)
    })
}

/// Hedef uygun mu? Uygunsa en yüksek kullanım yüzdesini döndürür (sıralama için).
fn target_load(t: &TargetInfo, from_profile: &str, snap: &Snapshot, cfg: &AutoHandoffSettings, history: &[Decision], now: DateTime<Utc>) -> Option<f64> {
    if t.profile_id == from_profile || !t.launchable || t.provider.ends_with("_web") || cooling(&t.profile_id, history, now) {
        return None;
    }
    let st = snap.providers.iter().find(|s| s.profile_id == t.profile_id && s.installed)?;
    let known: Vec<&LimitWindow> = st.windows.iter().filter(|w| w.used_percent.is_some()).collect();
    // Verisi yok ya da bayat (tükenmiş de sayılmaz, seçilmez de).
    if known.is_empty() || known.iter().any(|w| is_stale(w, now)) {
        return None;
    }
    let horizon = Duration::minutes(cfg.minutes_left as i64);
    let mut max = 0f64;
    for w in known {
        let used = w.used_percent.unwrap_or_default();
        if used >= cfg.threshold_percent || eta(w, now).is_some_and(|e| e <= horizon) {
            return None;
        }
        max = max.max(used);
    }
    Some(max)
}

fn pick_target<'a>(
    from_profile: &str,
    snap: &Snapshot,
    targets: &'a [TargetInfo],
    cfg: &AutoHandoffSettings,
    history: &[Decision],
    now: DateTime<Utc>,
) -> Option<&'a TargetInfo> {
    let mut ok: Vec<(&TargetInfo, f64)> =
        targets.iter().filter_map(|t| target_load(t, from_profile, snap, cfg, history, now).map(|l| (t, l))).collect();
    ok.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.profile_id.cmp(&b.0.profile_id)));
    if cfg.targets.is_empty() {
        return ok.first().map(|x| x.0);
    }
    // Liste sırası; araç kimliği o aracın en boş profiline uyar. Listede olmayan seçilmez.
    cfg.targets.iter().find_map(|want| ok.iter().find(|(t, _)| &t.profile_id == want || &t.provider == want).map(|x| x.0))
}

/// Saf karar: her profilin en son aktif oturumu için, baskı altındaki penceresine göre eylem.
pub fn decide(snap: &Snapshot, targets: &[TargetInfo], cfg: &AutoHandoffSettings, history: &[Decision], now: DateTime<Utc>) -> Vec<Plan> {
    if cfg.mode == AutoHandoffMode::Off {
        return vec![];
    }
    let mut out = vec![];
    for st in &snap.providers {
        // Yalnızca aktif oturum devredilir; birden çoksa en son kullanılan.
        let sess = st.sessions.iter().filter(|s| s.active).max_by_key(|s| s.last_activity);
        // En çok sıkışan pencere: önce tükenmesi en yakın, sonra en dolu.
        let Some((w, (used, e, reason))) = st
            .windows
            .iter()
            .filter_map(|w| pressure(w, cfg, now).map(|p| (w, p)))
            .min_by(|a, b| a.1 .1.unwrap_or(Duration::MAX).cmp(&b.1 .1.unwrap_or(Duration::MAX)).then(b.1 .0.total_cmp(&a.1 .0)))
        else {
            continue;
        };
        let from_label = if st.profile_label == "varsayılan" { st.name.clone() } else { format!("{} · {}", st.name, st.profile_label) };
        let label = w.label.as_ref().map(|l| format!(" ({l})")).unwrap_or_default();
        let reason = format!("{} penceresi{label}: {reason}", w.kind.as_str());
        let Some(sess) = sess else {
            // Aktif oturum yok: eski davranıştaki gibi pencere dönemi başına bir kez yalnızca uyar.
            let session_key = format!("{}|-{}:{}", st.profile_id, w.kind.as_str(), w.resets_at.map(|r| r.timestamp() / 60).unwrap_or_default());
            if history.iter().any(|d| d.session_key == session_key) {
                continue;
            }
            out.push(Plan {
                kind: Kind::Warn,
                decision: Decision {
                    session_key,
                    at: now,
                    from_profile: st.profile_id.clone(),
                    from_label,
                    session_id: String::new(),
                    session_title: None,
                    cwd: None,
                    window: w.kind.as_str().into(),
                    used_percent: used,
                    eta_minutes: e.map(|e| e.num_minutes()),
                    from_resets_at: w.resets_at,
                    to_profile: None,
                    to_label: None,
                    reason: format!("{reason}; devredilecek aktif oturum yok"),
                    outcome: Outcome::NoTarget,
                    detail: None,
                },
            });
            continue;
        };
        let session_key = format!("{}|{}", st.profile_id, sess.id);
        let done = |warn: bool| history.iter().any(|d| d.session_key == session_key && (d.outcome == Outcome::NoTarget) == warn);
        if done(false) {
            continue; // bu oturum için zaten karar verildi (bir kez)
        }
        let target = pick_target(&st.profile_id, snap, targets, cfg, history, now);
        let kind = match (target, cfg.mode) {
            (None, _) => Kind::Warn,
            (Some(_), AutoHandoffMode::Auto) => Kind::Handoff,
            _ => Kind::Suggest,
        };
        if kind == Kind::Warn && done(true) {
            continue;
        }
        out.push(Plan {
            kind,
            decision: Decision {
                session_key,
                at: now,
                from_profile: st.profile_id.clone(),
                from_label,
                session_id: sess.id.clone(),
                session_title: sess.title.clone(),
                cwd: sess.cwd.clone(),
                window: w.kind.as_str().into(),
                used_percent: used,
                eta_minutes: e.map(|e| e.num_minutes()),
                from_resets_at: w.resets_at,
                to_profile: target.map(|t| t.profile_id.clone()),
                to_label: target.map(|t| t.label.clone()),
                reason,
                outcome: match kind {
                    Kind::Warn => Outcome::NoTarget,
                    Kind::Suggest => Outcome::Suggested,
                    Kind::Handoff => Outcome::Pending,
                },
                detail: None,
            },
        });
    }
    out
}

// ---- kalıcı kayıt + çalıştırıcı ----

/// Bu cihazdaki hedef adayları (web hariç; komutu olmayanlar `launchable: false`).
pub fn local_targets() -> Vec<TargetInfo> {
    crate::profiles::all()
        .into_iter()
        .filter(|p| !crate::handoff::is_web(&p.provider))
        .map(|p| TargetInfo {
            launchable: crate::handoff::target_available(&p),
            label: crate::handoff::profile_label(&p),
            profile_id: p.id,
            provider: p.provider,
        })
        .collect()
}

fn ensure_table(store: &Store) -> Result<()> {
    store.conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS auto_handoffs(k TEXT PRIMARY KEY, at TEXT NOT NULL, json TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS ix_auto_at ON auto_handoffs(at);",
    )?;
    Ok(())
}

/// Son kararlar, yeniden eskiye.
pub fn history(store: &Store, limit: usize) -> Vec<Decision> {
    if ensure_table(store).is_err() {
        return vec![];
    }
    let Ok(mut q) = store.conn.prepare("SELECT json FROM auto_handoffs ORDER BY at DESC LIMIT ?1") else { return vec![] };
    q.query_map([limit as i64], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().filter_map(|j| serde_json::from_str(&j).ok()).collect())
        .unwrap_or_default()
}

/// Aynı süreçteki eşzamanlı değerlendirmeleri sıraya koyar (süreçler arası koruma: tablo anahtarı).
static RUN_LOCK: Mutex<()> = Mutex::new(());

/// Değerlendir, talep et, uygula. `exec` yalnızca `Kind::Handoff` için çağrılır; dönüşü paket yolu
/// gibi bir ayrıntıdır. Döndürülen kararlar bu çağrıda yeni talep edilenlerdir (bildirim için).
pub fn run(
    store: &Store,
    snap: &Snapshot,
    targets: &[TargetInfo],
    cfg: &AutoHandoffSettings,
    now: DateTime<Utc>,
    exec: &mut dyn FnMut(&Decision) -> std::result::Result<String, String>,
) -> Result<Vec<(Kind, Decision)>> {
    let _g = RUN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_table(store)?;
    let past = history(store, 500);
    apply(store, decide(snap, targets, cfg, &past, now), exec)
}

/// Planları talep edip uygular. Geçmişi eski okumuş (yarışan) bir değerlendirici de olsa talep satırı
/// oturum başına tek olduğu için eylem bir kez çalışır.
fn apply(store: &Store, plans: Vec<Plan>, exec: &mut dyn FnMut(&Decision) -> std::result::Result<String, String>) -> Result<Vec<(Kind, Decision)>> {
    let mut out = vec![];
    for plan in plans {
        let mut d = plan.decision.clone();
        // Önce talep: satır zaten varsa (başka değerlendirme / önceki çalışma) dokunma.
        let n = store.conn.execute(
            "INSERT OR IGNORE INTO auto_handoffs(k, at, json) VALUES(?1, ?2, ?3)",
            rusqlite::params![plan.claim_key(), d.at.to_rfc3339(), serde_json::to_string(&d)?],
        )?;
        if n == 0 {
            continue;
        }
        if plan.kind == Kind::Handoff {
            match exec(&d) {
                Ok(detail) => {
                    d.outcome = Outcome::HandedOff;
                    d.detail = Some(detail);
                }
                Err(e) => {
                    d.outcome = Outcome::Failed;
                    d.detail = Some(e);
                }
            }
            store.conn.execute(
                "UPDATE auto_handoffs SET json=?2 WHERE k=?1",
                rusqlite::params![plan.claim_key(), serde_json::to_string(&d)?],
            )?;
        }
        out.push((plan.kind, d));
    }
    Ok(out)
}

// ---- elle devir ----

/// Elle (kart / Devret düğmesi / mobil) devirden önce oturumu talep eder: satırı `Pending` yapar.
/// Aynı oturum için süren (`Pending`) ya da yapılmış (`HandedOff`) devir varsa reddeder. Öneri,
/// uyarı ya da başarısız kayıt üzerine elle devir serbesttir. Talep tek SQL deyimiyle yapılır.
pub fn claim_manual(store: &Store, d: &Decision) -> std::result::Result<(), String> {
    let e = |x: rusqlite::Error| x.to_string();
    ensure_table(store).map_err(|x| x.to_string())?;
    let json = serde_json::to_string(d).map_err(|x| x.to_string())?;
    let n = store
        .conn
        .execute("INSERT OR IGNORE INTO auto_handoffs(k, at, json) VALUES(?1, ?2, ?3)", rusqlite::params![d.session_key, d.at.to_rfc3339(), json])
        .map_err(e)?;
    if n == 1 {
        return Ok(());
    }
    let n = store
        .conn
        .execute(
            "UPDATE auto_handoffs SET at=?2, json=?3 WHERE k=?1 AND json_extract(json, '$.outcome') NOT IN ('pending', 'handed_off')",
            rusqlite::params![d.session_key, d.at.to_rfc3339(), json],
        )
        .map_err(e)?;
    if n == 1 {
        Ok(())
    } else {
        Err("bu oturum zaten devredildi ya da devri sürüyor".into())
    }
}

/// Elle devir kaydı (talep için). `session_key` otomatik devirle aynıdır.
pub fn manual_decision(from_profile: &str, from_label: &str, session_id: &str, to_profile: &str, to_label: &str, now: DateTime<Utc>) -> Decision {
    Decision {
        session_key: format!("{from_profile}|{session_id}"),
        at: now,
        from_profile: from_profile.into(),
        from_label: from_label.into(),
        session_id: session_id.into(),
        session_title: None,
        cwd: None,
        window: "elle".into(),
        used_percent: 0.0,
        eta_minutes: None,
        from_resets_at: None,
        to_profile: Some(to_profile.into()),
        to_label: Some(to_label.into()),
        reason: "elle devir".into(),
        outcome: Outcome::Pending,
        detail: None,
    }
}

/// Talep edilmiş elle devrin sonucunu yazar.
pub fn finish_manual(store: &Store, mut d: Decision, result: &std::result::Result<String, String>) -> Decision {
    match result {
        Ok(x) => {
            d.outcome = Outcome::HandedOff;
            d.detail = Some(x.clone());
        }
        Err(x) => {
            d.outcome = Outcome::Failed;
            d.detail = Some(x.clone());
        }
    }
    if let Ok(j) = serde_json::to_string(&d) {
        let _ = store.conn.execute("UPDATE auto_handoffs SET json=?2 WHERE k=?1", rusqlite::params![d.session_key, j]);
    }
    d
}

/// Açılışta geri yüklenecek öneri kartları: hâlâ `Suggested`, penceresi sıfırlanmamış, oturumu aktif.
pub fn open_suggestions(history: &[Decision], snap: &Snapshot, now: DateTime<Utc>) -> Vec<Decision> {
    history
        .iter()
        .filter(|d| {
            d.outcome == Outcome::Suggested
                && d.from_resets_at.map(|r| r > now).unwrap_or(d.at + Duration::hours(5) > now)
                && snap
                    .providers
                    .iter()
                    .any(|p| p.profile_id == d.from_profile && p.sessions.iter().any(|s| s.id == d.session_id && s.active))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProviderStatus, SessionInfo};

    type Ex = std::result::Result<String, String>;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-27T12:00:00Z").unwrap().with_timezone(&Utc)
    }

    /// 5 saatlik pencere: `used` yüzde, sıfırlanmaya `reset_in` dk, gözlem şimdi.
    fn win(used: f64, reset_in: i64) -> LimitWindow {
        LimitWindow {
            provider: "x".into(),
            account: None,
            kind: WindowKind::FiveHour,
            label: None,
            used_percent: Some(used),
            tokens_used: None,
            resets_at: Some(now() + Duration::minutes(reset_in)),
            source: "log".into(),
            observed_at: now(),
        }
    }

    fn status(profile: &str, windows: Vec<LimitWindow>, active: &[&str]) -> ProviderStatus {
        let provider = profile.split(':').next().unwrap().to_string();
        ProviderStatus {
            id: provider.clone(),
            name: provider.clone(),
            profile_id: profile.into(),
            profile_label: if profile.ends_with(":default") { "varsayılan".into() } else { profile.split(':').nth(1).unwrap().into() },
            installed: true,
            account: None,
            windows,
            sessions: active
                .iter()
                .enumerate()
                .map(|(i, id)| SessionInfo {
                    provider: provider.clone(),
                    id: (*id).into(),
                    title: Some(format!("t-{id}")),
                    cwd: Some("/tmp/p".into()),
                    origin: None,
                    model: None,
                    started_at: None,
                    last_activity: Some(now() - Duration::minutes(i as i64)),
                    active: !id.starts_with('_'),
                })
                .collect(),
            error: None,
        }
    }

    fn snap(v: Vec<ProviderStatus>) -> Snapshot {
        Snapshot { device: "t".into(), taken_at: now(), providers: v }
    }

    fn targets(s: &Snapshot) -> Vec<TargetInfo> {
        s.providers
            .iter()
            .map(|p| TargetInfo { profile_id: p.profile_id.clone(), provider: p.id.clone(), label: p.profile_id.clone(), launchable: true })
            .collect()
    }

    fn cfg(mode: AutoHandoffMode) -> AutoHandoffSettings {
        AutoHandoffSettings { mode, ..Default::default() }
    }

    fn one(s: &Snapshot, c: &AutoHandoffSettings, h: &[Decision]) -> Vec<Plan> {
        decide(s, &targets(s), c, h, now())
    }

    fn temp_store() -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("takip-auto-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = Store::open(&dir.join("t.db")).unwrap();
        (dir, st)
    }

    #[test]
    fn threshold_triggers_only_at_or_above() {
        let c = cfg(AutoHandoffMode::Auto);
        // %89, sıfırlanmaya 70 dk (geçen 230 dk): bu hızla ~28 dk kalır > 15 dk, eşik de aşılmadı → yok.
        let below = snap(vec![status("codex:default", vec![win(89.0, 10 + 60)], &["s1"]), status("claude_code:default", vec![win(10.0, 100)], &[])]);
        assert!(one(&below, &c, &[]).is_empty());
        let at = snap(vec![status("codex:default", vec![win(90.0, 60)], &["s1"]), status("claude_code:default", vec![win(10.0, 100)], &[])]);
        let p = one(&at, &c, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].kind, Kind::Handoff);
        assert_eq!(p[0].decision.to_profile.as_deref(), Some("claude_code:default"));
        assert!(p[0].decision.reason.contains("eşik"), "{}", p[0].decision.reason);
        // Kapalı kip: hiçbir şey.
        assert!(one(&at, &cfg(AutoHandoffMode::Off), &[]).is_empty());
        // Suggest kipi: öneri.
        assert_eq!(one(&at, &cfg(AutoHandoffMode::Suggest), &[])[0].kind, Kind::Suggest);
        // Tahmini veri tetiklemez.
        let mut est = at.clone();
        est.providers[0].windows[0].source = "claude-log-estimate".into();
        assert!(one(&est, &c, &[]).is_empty());
    }

    #[test]
    fn time_estimate_triggers_before_threshold() {
        let c = cfg(AutoHandoffMode::Auto);
        // %60, 4 saat kala: geçen 1 saat, hız %60/saat → %40 için 40 dk: 15 dk eşiği yok.
        let slow = snap(vec![status("codex:default", vec![win(60.0, 240)], &["s1"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        assert!(one(&slow, &c, &[]).is_empty());
        // %85, 4 saat kala: geçen 1 saat → %15 için ~10.6 dk ≤ 15 dk: eşik altında ama tetikler.
        let fast = snap(vec![status("codex:default", vec![win(85.0, 240)], &["s1"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        let p = one(&fast, &c, &[]);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].decision.eta_minutes, Some(10));
        assert!(p[0].decision.reason.contains("bu hızla"), "{}", p[0].decision.reason);
        // Eşik süresi ayarlanabilir: 5 dk'ya inince tetiklemez.
        let c5 = AutoHandoffSettings { minutes_left: 5, ..c };
        assert!(one(&fast, &c5, &[]).is_empty());
    }

    #[test]
    fn reset_coming_first_suppresses() {
        let c = cfg(AutoHandoffMode::Auto);
        // %95, geçen ~4s50dk → kalan ~%5 için ~15 dk; sıfırlanma 10 dk sonra: tükenmeden sıfırlanır.
        let s = snap(vec![status("codex:default", vec![win(95.0, 10)], &["s1"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        assert!(one(&s, &c, &[]).is_empty());
        // Hız bilinmiyor (pencere türü belirsiz) ama sıfırlanma eşik süresi içinde: bekle.
        let mut other = s.clone();
        other.providers[0].windows[0].kind = WindowKind::Other;
        assert!(one(&other, &c, &[]).is_empty());
        // Tükenmiş ve sıfırlanmaya 2 saat: tetikle.
        let gone = snap(vec![status("codex:default", vec![win(100.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        assert_eq!(one(&gone, &c, &[]).len(), 1);
    }

    #[test]
    fn only_active_session_and_once_per_session() {
        let c = cfg(AutoHandoffMode::Auto);
        let idle = snap(vec![status("codex:default", vec![win(95.0, 120)], &["_old"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        // Aktif olmayan oturum devredilmez; yalnızca (pencere dönemi başına bir kez) uyarılır.
        let p = one(&idle, &c, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].kind, p[0].decision.session_id.as_str(), p[0].decision.to_profile.as_deref()), (Kind::Warn, "", None));
        assert!(one(&idle, &c, &[p[0].decision.clone()]).is_empty());
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1", "s2"]), status("gemini:default", vec![win(5.0, 100)], &[])]);
        let p = one(&s, &c, &[]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].decision.session_id, "s1", "en son kullanılan aktif oturum");
        // Geçmişte karar varsa (başarısız olsa bile) tekrar yok.
        let mut d = p[0].decision.clone();
        d.outcome = Outcome::Failed;
        assert!(one(&s, &c, &[d]).is_empty());
    }

    #[test]
    fn target_selection_rules() {
        let c = cfg(AutoHandoffMode::Auto);
        let mut s = snap(vec![
            status("codex:default", vec![win(95.0, 120)], &["s1"]),
            status("codex:is", vec![win(30.0, 200)], &[]),
            status("claude_code:default", vec![win(50.0, 200)], &[]),
            status("gemini:default", vec![win(92.0, 200)], &[]), // eşiğin üstünde
            status("opencode:default", vec![], &[]),             // verisi yok
        ]);
        // Liste boş: en boş uygun profil; aynı aracın başka hesabı da olabilir.
        assert_eq!(one(&s, &c, &[])[0].decision.to_profile.as_deref(), Some("codex:is"));
        // Liste: sırayla; araç kimliği o aracın profiline uyar; eşik üstü / verisiz atlanır.
        let l = AutoHandoffSettings { targets: vec!["gemini".into(), "opencode".into(), "claude_code".into(), "codex:is".into()], ..c.clone() };
        assert_eq!(one(&s, &l, &[])[0].decision.to_profile.as_deref(), Some("claude_code:default"));
        // Listede olmayan seçilmez.
        let only = AutoHandoffSettings { targets: vec!["gemini".into()], ..c.clone() };
        assert_eq!(one(&s, &only, &[])[0].kind, Kind::Warn);
        // Komutu olmayan profil seçilmez.
        let mut t = targets(&s);
        t.iter_mut().filter(|x| x.profile_id == "codex:is").for_each(|x| x.launchable = false);
        assert_eq!(decide(&s, &t, &c, &[], now())[0].decision.to_profile.as_deref(), Some("claude_code:default"));
        // Hedef hızla tükeniyorsa (15 dk içinde) seçilmez: claude %85, 4 saat kala.
        s.providers[1].windows = vec![win(85.0, 240)];
        s.providers[2].windows = vec![win(85.0, 240)];
        assert_eq!(one(&s, &c, &[])[0].kind, Kind::Warn);
    }

    #[test]
    fn no_target_only_warns_once_and_later_can_hand_off() {
        let c = cfg(AutoHandoffMode::Auto);
        let full = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(96.0, 100)], &[])]);
        let (dir, st) = temp_store();
        let mut calls = 0;
        let mut exec = |_: &Decision| -> Ex {
            calls += 1;
            Ok("p".into())
        };
        // (Gemini'nin kendisi de dolu ve aktif oturumu yok: o da ayrıca uyarılır.)
        let r: Vec<_> = run(&st, &full, &targets(&full), &c, now(), &mut exec).unwrap().into_iter().filter(|x| x.1.from_profile == "codex:default").collect();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].0, r[0].1.outcome), (Kind::Warn, Outcome::NoTarget));
        // Tekrar uyarmaz.
        assert!(run(&st, &full, &targets(&full), &c, now(), &mut exec).unwrap().is_empty());
        // Hedef boşalınca aynı oturum devredilebilir.
        let freed = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 300)], &[])]);
        let r = run(&st, &freed, &targets(&freed), &c, now(), &mut exec).unwrap();
        assert_eq!(r[0].1.outcome, Outcome::HandedOff);
        drop(exec);
        assert_eq!(calls, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_ping_pong_back_to_full_source() {
        let c = cfg(AutoHandoffMode::Auto);
        let (dir, st) = temp_store();
        let mut exec = |_: &Decision| -> Ex { Ok("p".into()) };
        // A (codex) dolu → B (gemini).
        let s1 = snap(vec![status("codex:default", vec![win(95.0, 120)], &["a1"]), status("gemini:default", vec![win(10.0, 200)], &[])]);
        let r = run(&st, &s1, &targets(&s1), &c, now(), &mut exec).unwrap();
        assert_eq!(r[0].1.to_profile.as_deref(), Some("gemini:default"));
        // B'de yeni oturum doldu; A'nın verisi eskimiş ve düşük görünse bile penceresi sıfırlanmadı: A'ya dönme.
        let later = now() + Duration::minutes(30);
        let seen = |mut w: LimitWindow, t: DateTime<Utc>| {
            w.observed_at = t;
            w
        };
        let s2 = snap(vec![status("codex:default", vec![seen(win(40.0, 300), later)], &["a1"]), status("gemini:default", vec![seen(win(97.0, 200), later)], &["b1"])]);
        let r = run(&st, &s2, &targets(&s2), &c, later, &mut exec).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, Kind::Warn, "{:?}", r[0].1);
        // A'nın penceresi sıfırlandıktan sonra A yine hedef olabilir (başka bir oturum için).
        let after_reset = now() + Duration::minutes(130);
        let s3 = snap(vec![status("codex:default", vec![seen(win(5.0, 300), after_reset)], &["a1"]), status("gemini:default", vec![seen(win(97.0, 200), after_reset)], &["b2"])]);
        let r = run(&st, &s3, &targets(&s3), &c, after_reset, &mut exec).unwrap();
        assert_eq!(r[0].1.to_profile.as_deref(), Some("codex:default"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn restart_does_not_hand_off_again_and_failure_is_not_retried() {
        let c = cfg(AutoHandoffMode::Auto);
        let dir = std::env::temp_dir().join(format!("takip-auto-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("t.db");
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let mut calls = 0;
        {
            let st = Store::open(&db).unwrap();
            let mut exec = |_: &Decision| -> Ex {
                calls += 1;
                Err("terminal açılamadı".into())
            };
            let r = run(&st, &s, &targets(&s), &c, now(), &mut exec).unwrap();
            assert_eq!(r[0].1.outcome, Outcome::Failed);
            assert!(run(&st, &s, &targets(&s), &c, now(), &mut exec).unwrap().is_empty());
        }
        // "Yeniden başlatma": yeni bağlantı, aynı veritabanı.
        let st = Store::open(&db).unwrap();
        let mut exec = |_: &Decision| -> Ex {
            calls += 1;
            Ok("p".into())
        };
        assert!(run(&st, &s, &targets(&s), &c, now() + Duration::minutes(1), &mut exec).unwrap().is_empty());
        drop(exec);
        assert_eq!(calls, 1);
        let h = history(&st, 10);
        assert_eq!((h.len(), h[0].outcome), (1, Outcome::Failed));
        assert_eq!(h[0].detail.as_deref(), Some("terminal açılamadı"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn concurrent_evaluations_hand_off_once() {
        let c = cfg(AutoHandoffMode::Auto);
        let dir = std::env::temp_dir().join(format!("takip-auto-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("t.db");
        Store::open(&db).unwrap();
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (db, s, c, calls) = (db.clone(), s.clone(), c.clone(), calls.clone());
                std::thread::spawn(move || {
                    let st = Store::open(&db).unwrap();
                    st.conn.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
                    let mut exec = |_: &Decision| -> Ex {
                        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        Ok("p".into())
                    };
                    run(&st, &s, &targets(&s), &c, now(), &mut exec).unwrap().len()
                })
            })
            .collect();
        let made: usize = threads.into_iter().map(|t| t.join().unwrap()).sum();
        assert_eq!((made, calls.load(std::sync::atomic::Ordering::SeqCst)), (1, 1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn racing_evaluator_with_stale_history_does_not_repeat() {
        // İki değerlendirici aynı (boş) geçmişi okumuş; kilit yokmuş gibi ikisi de uygular.
        let c = cfg(AutoHandoffMode::Auto);
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let (dir, st) = temp_store();
        ensure_table(&st).unwrap();
        let plans = decide(&s, &targets(&s), &c, &[], now());
        let mut calls = 0;
        let mut exec = |_: &Decision| -> Ex {
            calls += 1;
            Ok("p".into())
        };
        assert_eq!(apply(&st, plans.clone(), &mut exec).unwrap().len(), 1);
        assert!(apply(&st, plans, &mut exec).unwrap().is_empty());
        drop(exec);
        assert_eq!(calls, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn win_seen(used: f64, reset_in: i64, seen_ago: i64) -> LimitWindow {
        LimitWindow { observed_at: now() - Duration::minutes(seen_ago), ..win(used, reset_in) }
    }

    #[test]
    fn stale_source_measurement_does_not_trigger() {
        let c = cfg(AutoHandoffMode::Auto);
        // 3 saat önce %50 görülmüş, sıfırlanmaya 60 dk: eski hesap "~0 dk" deyip devrederdi.
        let w = win_seen(50.0, 60, 180);
        assert_eq!(eta(&w, now()), None);
        let s = snap(vec![status("codex:default", vec![w], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        assert!(one(&s, &c, &[]).is_empty());
        // Bayat ama eşiğin üstünde de tetiklemez (veri yok sayılır).
        let s = snap(vec![status("codex:default", vec![win_seen(97.0, 120, 30)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        assert!(one(&s, &c, &[]).is_empty());
        // Sınırın içinde (9 dk) hâlâ geçerli.
        let s = snap(vec![status("codex:default", vec![win_seen(97.0, 120, 9)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        assert_eq!(one(&s, &c, &[]).len(), 1);
    }

    #[test]
    fn stale_target_is_no_data_not_exhausted() {
        let c = cfg(AutoHandoffMode::Auto);
        // Gemini 3 saat önce %30 görülmüş: tükenmiş sayılmamalı ama veri de yok → seçilmez.
        let g = win_seen(30.0, 200, 180);
        assert_eq!(eta(&g, now()), None);
        let s = snap(vec![
            status("codex:default", vec![win(95.0, 120)], &["s1"]),
            status("gemini:default", vec![g.clone()], &[]),
            status("claude_code:default", vec![win(60.0, 200)], &[]),
        ]);
        assert_eq!(one(&s, &c, &[])[0].decision.to_profile.as_deref(), Some("claude_code:default"));
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![g], &[])]);
        assert_eq!(one(&s, &c, &[])[0].kind, Kind::Warn);
    }

    #[test]
    fn auto_row_is_pending_during_exec_and_pending_is_not_retried() {
        let c = cfg(AutoHandoffMode::Auto);
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let (dir, st) = temp_store();
        let mut seen = None;
        let mut exec = |_: &Decision| -> Ex {
            seen = Some(history(&st, 1)[0].outcome);
            Ok("p".into())
        };
        let r = run(&st, &s, &targets(&s), &c, now(), &mut exec).unwrap();
        drop(exec);
        assert_eq!((seen, r[0].1.outcome), (Some(Outcome::Pending), Outcome::HandedOff));
        assert_eq!(history(&st, 1)[0].outcome, Outcome::HandedOff);
        // Çökme benzetimi: başka bir oturum Pending kalmış; tekrar denenmez, geçmişte bekliyor görünür.
        let mut d = r[0].1.clone();
        d.session_key = "codex:default|s2".into();
        d.session_id = "s2".into();
        d.outcome = Outcome::Pending;
        st.conn.execute("INSERT INTO auto_handoffs VALUES(?1,?2,?3)", rusqlite::params![d.session_key, d.at.to_rfc3339(), serde_json::to_string(&d).unwrap()]).unwrap();
        let s2 = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s2"]), status("claude_code:default", vec![win(5.0, 200)], &[])]);
        let mut calls = 0;
        let mut exec = |_: &Decision| -> Ex {
            calls += 1;
            Ok("p".into())
        };
        assert!(run(&st, &s2, &targets(&s2), &c, now(), &mut exec).unwrap().is_empty());
        drop(exec);
        assert_eq!(calls, 0);
        assert!(history(&st, 10).iter().any(|x| x.session_id == "s2" && x.outcome == Outcome::Pending));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manual_handoff_is_recorded_and_blocks_repeats() {
        let c = cfg(AutoHandoffMode::Auto);
        let (dir, st) = temp_store();
        let d = manual_decision("codex:default", "Codex", "s1", "gemini:default", "Gemini", now());
        claim_manual(&st, &d).unwrap();
        // Sürerken ikinci tık reddedilir.
        assert!(claim_manual(&st, &d).is_err());
        finish_manual(&st, d.clone(), &Ok("p".into()));
        assert!(claim_manual(&st, &d).is_err(), "yapılmış devir tekrar edilmez");
        // Otomatik değerlendirme de bu oturumu yeniden devretmez.
        let s = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let mut exec = |_: &Decision| -> Ex { panic!("elle devredilmiş oturum tekrar devredildi") };
        assert!(run(&st, &s, &targets(&s), &c, now(), &mut exec).unwrap().is_empty());
        // Öneri ya da başarısız kayıt üzerine elle devir serbest.
        let d2 = manual_decision("codex:default", "Codex", "s2", "gemini:default", "Gemini", now());
        claim_manual(&st, &d2).unwrap();
        finish_manual(&st, d2.clone(), &Err("x".into()));
        claim_manual(&st, &d2).unwrap();
        let sg = snap(vec![status("codex:default", vec![win(95.0, 120)], &["s3"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let r = run(&st, &sg, &targets(&sg), &cfg(AutoHandoffMode::Suggest), now(), &mut exec).unwrap();
        assert_eq!(r[0].1.outcome, Outcome::Suggested);
        claim_manual(&st, &manual_decision("codex:default", "Codex", "s3", "gemini:default", "Gemini", now())).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn suggestions_are_restored_while_still_valid() {
        let c = cfg(AutoHandoffMode::Suggest);
        let s = snap(vec![
            status("codex:default", vec![win(95.0, 120)], &["s1"]),
            status("claude_code:default", vec![win(96.0, 60)], &["c1"]),
            status("gemini:default", vec![win(5.0, 200)], &[]),
        ]);
        let h: Vec<Decision> = one(&s, &c, &[]).into_iter().map(|p| p.decision).collect();
        assert_eq!(h.len(), 2);
        assert_eq!(open_suggestions(&h, &s, now()).len(), 2);
        // Oturum artık aktif değil → geri gelmez; pencere sıfırlandı → geri gelmez.
        let mut s2 = s.clone();
        s2.providers[0].sessions[0].active = false;
        assert_eq!(open_suggestions(&h, &s2, now()).len(), 1);
        assert_eq!(open_suggestions(&h, &s, now() + Duration::minutes(90)).len(), 1);
        // Devredilmiş kayıt geri gelmez.
        let mut h2 = h.clone();
        h2[0].outcome = Outcome::HandedOff;
        assert_eq!(open_suggestions(&h2, &s, now()).len(), 1);
    }

    #[test]
    fn default_settings_never_hand_off_by_themselves() {
        let s = snap(vec![status("codex:default", vec![win(100.0, 120)], &["s1"]), status("gemini:default", vec![win(5.0, 200)], &[])]);
        let (dir, st) = temp_store();
        let mut exec = |_: &Decision| -> Ex { panic!("varsayılan ayarla devir eylemi çalışmamalı") };
        let r = run(&st, &s, &targets(&s), &crate::settings::Settings::default().auto_handoff, now(), &mut exec).unwrap();
        assert_eq!(r[0].0, Kind::Suggest);
        let _ = std::fs::remove_dir_all(dir);
    }
}
