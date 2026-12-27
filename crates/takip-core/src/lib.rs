pub mod advice;
pub mod autohandoff;
pub mod bridge;
pub mod chat;
pub mod cost;
pub mod crypto;
pub mod desktop;
pub mod handoff;
pub mod launch;
pub mod model;
pub mod mongo;
pub mod mssql;
pub mod notifications;
pub mod order;
pub mod pg;
pub mod placement;
pub mod profiles;
pub mod providers;
pub mod reminder;
pub mod report;
pub mod settings;
pub mod store;
pub mod sync;
pub mod synccheck;

use chrono::{Duration, Utc};
use model::{ProviderStatus, Snapshot};
use std::path::PathBuf;

/// Uygulamanın yerel veri dizini: `~/.takip` (TAKIP_HOME ile değiştirilebilir).
pub fn data_dir() -> PathBuf {
    std::env::var_os("TAKIP_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".takip"))
}

pub fn device_name() -> String {
    sysinfo::System::host_name().unwrap_or_else(|| "bilinmeyen-cihaz".into())
}

/// Anlık görüntü + son 24 saatin token olayları üzerinden öneriler.
pub fn collect_advice(snap: &Snapshot, settings: &settings::Settings) -> Vec<advice::Advice> {
    let now = Utc::now();
    let providers = providers::all();
    let inputs: Vec<advice::Input> = snap
        .providers
        .iter()
        .map(|status| {
            let events = providers
                .iter()
                .find(|(prof, p)| prof.id == status.profile_id && p.detect())
                .and_then(|(_, p)| p.token_events(now - Duration::hours(24)).ok())
                .unwrap_or_default();
            advice::Input { status, events }
        })
        .collect();
    let reminders = reminder::candidates(snap, settings);
    advice::evaluate(&inputs, &reminders, settings, now)
}

/// Son 30 günün token olaylarından API eşdeğeri maliyet raporu (günlükleri okur; ana döngüde çağırmayın).
pub fn collect_cost() -> cost::CostReport {
    let now = chrono::Local::now();
    // 30 yerel gün + saat dilimi payı; kesin sınırı `cost::build` uygular.
    let since = now.with_timezone(&Utc) - Duration::days(31);
    let (table, warning) = cost::load(&data_dir());
    let mut warnings: Vec<String> = warning.into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    let mut inputs = vec![];
    for (prof, p) in providers::all() {
        if !p.detect() {
            continue;
        }
        let account = match profiles::account_note(&prof.id) {
            Some(n) => format!("{} · {} ({n})", p.name(), prof.label()),
            None => format!("{} · {}", p.name(), prof.label()),
        };
        match p.token_events(since) {
            Ok(mut events) => {
                // Aynı dizini gösteren iki profil çift saymasın.
                events.retain(|e| e.key.is_empty() || seen.insert((e.provider.clone(), e.key.clone())));
                inputs.push(cost::Input { tool: p.name().into(), account, events });
            }
            Err(e) => warnings.push(format!("{account}: token verisi okunamadı ({e})")),
        }
    }
    let mut report = cost::build(&inputs, &table, now);
    report.warning = (!warnings.is_empty()).then(|| warnings.join(" · "));
    report
}

/// Tüm adaptörlerden anlık durum toplar. Bir adaptörün hatası diğerlerini durdurmaz.
pub fn collect(session_lookback: Duration) -> Snapshot {
    let since = Utc::now() - session_lookback;
    let providers = providers::all()
        .into_iter()
        .filter_map(|(prof, p)| {
            let installed = p.detect();
            // Kurulu olmayan araçların varsayılan profilini gizle; eklenen profiller (henüz giriş
            // yapılmamış olsa da) görünsün.
            if !installed && prof.is_default() {
                return None;
            }
            let mut st = ProviderStatus {
                id: p.id().into(),
                name: p.name().into(),
                profile_id: prof.id.clone(),
                profile_label: prof.label(),
                installed,
                account: None,
                windows: vec![],
                sessions: vec![],
                error: None,
            };
            if installed {
                let mut errs = vec![];
                match p.usage() {
                    Ok(w) => st.windows = w,
                    Err(e) => errs.push(e.to_string()),
                }
                match p.sessions(since) {
                    Ok(mut s) => {
                        s.sort_by(|a, b| b.active.cmp(&a.active).then(b.last_activity.cmp(&a.last_activity)));
                        st.sessions = s;
                    }
                    Err(e) => errs.push(e.to_string()),
                }
                if !errs.is_empty() {
                    st.error = Some(errs.join("; "));
                }
                st.account = p.account();
            }
            // Elle yazılmış hesap notu.
            if let Some(n) = profiles::account_note(&prof.id) {
                st.account.get_or_insert_with(Default::default).note = Some(n);
            }
            Some(st)
        })
        .collect();
    Snapshot { device: device_name(), taken_at: Utc::now(), providers }
}
