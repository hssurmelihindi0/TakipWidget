//! "Kota sıfırlanmak üzere ama hâlâ kullanılabilir hakkın var" uyarısı.
//!
//! Her pencere (5 saatlik / haftalık) için: sıfırlanmaya `before_minutes` dakikadan az kaldıysa ve
//! kalan yüzde `min_remaining_percent` üzerindeyse bir kez uyarır (aynı sıfırlama dönemi için tekrar etmez).

use crate::model::{Snapshot, WindowKind};
use crate::settings::Settings;
use crate::store::Store;
use chrono::Utc;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Reminder {
    pub profile_id: String,
    pub title: String,
    pub body: String,
}

pub(crate) fn human(mins: i64) -> String {
    if mins >= 24 * 60 {
        format!("{} gün {} saat", mins / 1440, (mins % 1440) / 60)
    } else if mins >= 60 {
        format!("{} saat {} dk", mins / 60, mins % 60)
    } else {
        format!("{mins} dk")
    }
}

/// Koşulu şu an sağlayan uyarılar (anahtarıyla). Kayıt tutmaz; öneri listesi de bunu kullanır.
pub fn candidates(snap: &Snapshot, settings: &Settings) -> Vec<(String, Reminder)> {
    let r = &settings.reminder;
    if !r.enabled {
        return vec![];
    }
    let now = Utc::now();
    let mut out = vec![];
    for st in &snap.providers {
        for w in &st.windows {
            let rule = match w.kind {
                WindowKind::FiveHour => &r.five_hour,
                WindowKind::Weekly => &r.weekly,
                _ => continue,
            };
            // Tahmini değerlerle uyarma (yanlış alarm olmasın).
            let (Some(used), Some(reset)) = (w.used_percent, w.resets_at) else { continue };
            if !rule.enabled || w.source.ends_with("estimate") {
                continue;
            }
            let left_min = (reset - now).num_minutes();
            let remaining = 100.0 - used;
            if left_min <= 0 || left_min > rule.before_minutes as i64 || remaining < rule.min_remaining_percent {
                continue;
            }
            let key = format!("remind:{}:{}:{}:{}", st.profile_id, w.kind.as_str(), w.label.as_deref().unwrap_or(""), reset.timestamp() / 60);
            let kind = if w.kind == WindowKind::FiveHour { "5 saatlik" } else { "haftalık" };
            let label = w.label.as_ref().map(|l| format!(" ({l})")).unwrap_or_default();
            out.push((key, Reminder {
                profile_id: st.profile_id.clone(),
                title: format!("{}: kullanılmamış kota", st.name),
                body: format!(
                    "{} hakkın{} {} sonra sıfırlanıyor; hâlâ %{:.0} kullanılabilir.",
                    kind,
                    label,
                    human(left_min),
                    remaining
                ),
            }));
        }
    }
    out
}

/// Henüz bildirilmemiş uyarılar; döndürdüklerini bildirildi olarak işaretler.
pub fn evaluate(snap: &Snapshot, settings: &Settings, store: &Store) -> Vec<Reminder> {
    candidates(snap, settings)
        .into_iter()
        .filter_map(|(key, rem)| {
            if store.meta_get(&key).is_some() {
                return None;
            }
            let _ = store.meta_set(&key, &Utc::now().to_rfc3339());
            Some(rem)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LimitWindow, ProviderStatus};

    fn snap(used: f64, mins_left: i64, source: &str) -> Snapshot {
        let now = Utc::now();
        Snapshot {
            device: "t".into(),
            taken_at: now,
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
                    resets_at: Some(now + chrono::Duration::minutes(mins_left)),
                    source: source.into(),
                    observed_at: now,
                }],
                sessions: vec![],
                error: None,
            }],
        }
    }

    #[test]
    fn reminds_once_within_window() {
        let dir = std::env::temp_dir().join(format!("takip-rem-{}", uuid::Uuid::new_v4()));
        std::env::set_var("TAKIP_HOME", &dir);
        let st = Store::open_default().unwrap();
        let s = Settings::default(); // 5 saatlik: 60 dk kala, en az %40 kaldıysa
        // Çok kullanılmış: uyarma.
        assert!(evaluate(&snap(80.0, 30, "x"), &s, &st).is_empty());
        // Sıfırlanmaya çok var: uyarma.
        assert!(evaluate(&snap(10.0, 200, "x"), &s, &st).is_empty());
        // Tahmini veri: uyarma.
        assert!(evaluate(&snap(10.0, 30, "log-estimate"), &s, &st).is_empty());
        // Uyar, metin doğru.
        let snap1 = snap(25.0, 30, "x");
        let r = evaluate(&snap1, &s, &st);
        assert_eq!(r.len(), 1);
        assert!(r[0].body.contains("%75"), "{}", r[0].body);
        // Aynı dönem için tekrar etme.
        assert!(evaluate(&snap1, &s, &st).is_empty());
        // Kapalıyken uyarma.
        let mut off = Settings::default();
        off.reminder.enabled = false;
        assert!(evaluate(&snap(5.0, 20, "x"), &off, &st).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
