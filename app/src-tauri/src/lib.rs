mod lan;
mod window;

use chrono::{DateTime, Duration, Timelike, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Mutex;
use takip_core::{
    handoff::{self, HandoffResult, Trigger},
    model::Snapshot,
    profiles::{self, Profile},
    report::{self, MonthlyReport},
    settings::{HandoffMode, Settings, SyncSettings},
    store::Store,
    sync::{self, RemoteHandoff, RemoteSession, SyncStatus},
    synccheck::{self, SyncCheck},
};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};
use tauri_plugin_notification::NotificationExt;
use takip_core::notifications::{self, Notice, Tab};

#[derive(Default)]
struct AppState {
    last: Mutex<Option<Snapshot>>,
    /// Kullanıcının henüz yanıtlamadığı devir tetikleri (manual / notify modları).
    pending: Mutex<Vec<Trigger>>,
    sync: Mutex<SyncStatus>,
    /// Bu cihaza gelen, kullanıcı onayı bekleyen devirler.
    incoming: Mutex<Vec<RemoteHandoff>>,
    /// Bildirimi zaten gösterilmiş devir kimlikleri.
    notified: Mutex<std::collections::HashSet<String>>,
    /// Sohbetlere gönderilen mesajlar ve yanıtları (son 100).
    chats: Mutex<Vec<ChatEntry>>,
    /// Şu an çalıştırılan uzak komutlar (iki kez çalışmasın).
    running_cmds: Mutex<std::collections::HashSet<String>>,
    /// Son "kullanılmamış kota" hatırlatmaları (arayüzde gösterilir).
    reminders: Mutex<Vec<takip_core::reminder::Reminder>>,
    /// Açılışta kalıcı öneri kartları geri yüklendi mi?
    restored: std::sync::atomic::AtomicBool,
    /// Bildirim için önerilerin en son hesaplandığı an (token olaylarını okumak pahalı).
    advice_checked: Mutex<Option<std::time::Instant>>,
}

/// Kartı ekler; aynı anahtarlı eski kart yerine geçer.
fn push_card(state: &AppState, t: Trigger) {
    let mut v = state.pending.lock().unwrap();
    v.retain(|x| x.key != t.key);
    v.push(t);
}

/// Devredilen oturumun bütün kartlarını kaldırır.
fn drop_session_cards(app: &AppHandle, from_profile: &str, session_id: &str) {
    let st = app.state::<AppState>();
    st.pending.lock().unwrap().retain(|t| !(t.from_profile == from_profile && t.session_id.as_deref() == Some(session_id)));
    let _ = app.emit("triggers", &*st.pending.lock().unwrap());
}

/// Elle devir: oturumu talep et (süren / yapılmış devir varsa reddet), devret, sonucu kaydet.
fn guarded_handoff<T>(
    app: &AppHandle,
    from_profile: &str,
    session_id: &str,
    to_key: &str,
    to_label: &str,
    run: impl FnOnce() -> R<T>,
    detail: impl Fn(&T) -> String,
) -> R<T> {
    use takip_core::autohandoff;
    let from_label = profiles::get(from_profile).map(|p| handoff::profile_label(&p)).unwrap_or_else(|| from_profile.into());
    let d = autohandoff::manual_decision(from_profile, &from_label, session_id, to_key, to_label, Utc::now());
    let store = Store::open_default().map_err(err)?;
    autohandoff::claim_manual(&store, &d)?;
    let r = run();
    let rec = r.as_ref().map(&detail).map_err(Clone::clone);
    autohandoff::finish_manual(&store, d, &rec);
    if r.is_ok() {
        drop_session_cards(app, from_profile, session_id);
    }
    r
}

fn local_handoff(app: &AppHandle, from_profile: &str, session_id: &str, to_profile: &str, mode: &str) -> R<HandoffResult> {
    let to_label = profiles::get(to_profile).map(|p| handoff::profile_label(&p)).ok_or_else(|| format!("hedef profil yok: {to_profile}"))?;
    guarded_handoff(
        app,
        from_profile,
        session_id,
        to_profile,
        &to_label,
        || {
            let r = handoff::execute(from_profile, session_id, to_profile, mode).map_err(err)?;
            if r.launched {
                Ok(r)
            } else {
                Err(format!("paket yazıldı ama terminal açılamadı: {}", r.package_path.display()))
            }
        },
        |r| r.package_path.to_string_lossy().into_owned(),
    )
}

/// Sohbete gönderilen bir mesaj ve sonucu.
#[derive(Clone, Serialize)]
struct ChatEntry {
    id: String,
    session_id: String,
    profile_id: String,
    /// Başka cihaza gönderildiyse o cihazın kimliği.
    device_id: Option<String>,
    kind: String,
    text: Option<String>,
    pending: bool,
    ok: bool,
    output: Option<String>,
    error: Option<String>,
    at: DateTime<Utc>,
}

/// Yerel saatle gece yarısından bu yana dakika (sessiz saatler).
fn local_minute() -> u32 {
    let t = chrono::Local::now();
    t.hour() * 60 + t.minute()
}

/// Bildirimin kimliği tıklamada açılacak sekmeyi taşır. Dönen metin kullanılan yolu söyler.
/// macOS dev'de eklenti "com.apple.Terminal" adına yollar ve Terminal kayıtlı değilse bildirim
/// sessizce düşer; orada osascript kullanılır (tıklama widget'ı açmaz).
fn show_notice(app: &AppHandle, n: &Notice) -> R<&'static str> {
    match notifications::route(cfg!(target_os = "macos"), tauri::is_dev()) {
        notifications::Route::Osascript => {
            let out = std::process::Command::new("/usr/bin/osascript")
                .arg("-e")
                .arg(notifications::osascript_script(n))
                .output()
                .map_err(|e| format!("osascript çalıştırılamadı: {e}"))?;
            if !out.status.success() {
                return Err(format!("osascript: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            Ok("osascript (geliştirme sürümü; Sistem Ayarları'nda \"Script Editor\")")
        }
        notifications::Route::Plugin => {
            app.notification().builder().id(n.tab.id()).title(&n.title).body(&n.body).show().map_err(|e| format!("bildirim eklentisi: {e}"))?;
            Ok("bildirim eklentisi")
        }
    }
}

fn show_logged(app: &AppHandle, n: &Notice) {
    if let Err(e) = show_notice(app, n) {
        eprintln!("bildirim gösterilemedi ({}): {e}", n.title);
    }
}

/// Olay bildirimi (devir vb.): genel kapalı / sessiz saat / hız sınırı kapısından geçer.
fn notify_tab(app: &AppHandle, title: &str, body: &str, tab: Tab) {
    let cfg = Settings::load().notifications;
    let new = vec![Notice::new(title, body, tab)];
    let out = match Store::open_default() {
        Ok(store) => notifications::run(&store, |st| notifications::deliver(new, &cfg, st, Utc::now(), local_minute())),
        Err(e) => return eprintln!("store: {e}"),
    };
    for n in &out {
        show_logged(app, n);
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    notify_tab(app, title, body, Tab::Advice)
}

/// Kota eşiği, sıfırlanma, bağlam ve kullanılmamış kota bildirimleri.
fn send_notifications(app: &AppHandle, snap: &Snapshot, settings: &Settings, store: &Store, reminders: &[takip_core::reminder::Reminder]) {
    let cfg = &settings.notifications;
    let state = app.state::<AppState>();
    let due = cfg.enabled && cfg.context && {
        let mut at = state.advice_checked.lock().unwrap();
        let due = at.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(120));
        if due {
            *at = Some(std::time::Instant::now());
        }
        due
    };
    let advice = if due { takip_core::collect_advice(snap, settings) } else { vec![] };
    let out = notifications::run(store, |st| notifications::evaluate(snap, &advice, reminders, cfg, st, Utc::now(), local_minute()));
    for n in &out {
        show_logged(app, n);
    }
}

#[tauri::command]
async fn test_notification(app: AppHandle) -> R<String> {
    // Deneme: genel kapalı, sessiz saat ve hız sınırı uygulanmaz.
    let n = Notice::new("TakipWidget deneme bildirimi", "Bildirimler çalışıyor.", Tab::Usage);
    match show_notice(&app, &n) {
        Ok(via) => Ok(format!("Deneme bildirimi gönderildi: {via}")),
        Err(e) => {
            eprintln!("deneme bildirimi: {e}");
            Err(format!("Deneme bildirimi gönderilemedi: {e}"))
        }
    }
}

/// Kota dolmak üzere olan aktif oturumlar: `autohandoff` karar verir (oturum başına bir kez, kalıcı).
/// suggest → bildirim + "Şimdi devret" kartı; auto → hedefi aç + bildirim. Kaynak oturuma dokunulmaz.
fn handle_triggers(app: &AppHandle, snap: &Snapshot, store: &Store) {
    use takip_core::autohandoff::{self, Kind, Outcome};
    let settings = Settings::load();
    let targets = autohandoff::local_targets();
    let mut exec = |d: &autohandoff::Decision| -> R<String> {
        let to = d.to_profile.as_deref().ok_or("hedef yok")?;
        let r = handoff::execute(&d.from_profile, &d.session_id, to, "auto").map_err(err)?;
        if !r.launched {
            return Err(format!("paket yazıldı ama terminal açılamadı: {}", r.package_path.display()));
        }
        Ok(r.package_path.to_string_lossy().into_owned())
    };
    let decisions = match autohandoff::run(store, snap, &targets, &settings.auto_handoff, Utc::now(), &mut exec) {
        Ok(d) => d,
        Err(e) => return eprintln!("otomatik devir: {e}"),
    };
    let state = app.state::<AppState>();
    // Açılışta: kalıcı kayıtta hâlâ geçerli olan önerilerin kartlarını geri getir.
    if !state.restored.swap(true, std::sync::atomic::Ordering::SeqCst) {
        for d in autohandoff::open_suggestions(&autohandoff::history(store, 500), snap, Utc::now()) {
            push_card(&state, Trigger::from(&d));
        }
    }
    for (kind, d) in &decisions {
        let what = format!("{}: {}", d.from_label, d.session_title.clone().unwrap_or_else(|| d.session_id.chars().take(8).collect()));
        let to = d.to_label.clone().unwrap_or_default();
        match (kind, d.outcome) {
            (Kind::Handoff, Outcome::HandedOff) => {
                state.pending.lock().unwrap().retain(|t| !(t.from_profile == d.from_profile && t.session_id.as_deref() == Some(d.session_id.as_str())));
                notify(
                    app,
                    "Otomatik devredildi",
                    &format!("{what} → {to}. Kaynak oturum açık bırakıldı; istemiyorsan yeni terminali kapatman yeterli. ({})", d.reason),
                )
            }
            (Kind::Handoff, _) => notify(app, "Otomatik devir başarısız", &format!("{what} → {to}: {}. Bu oturum tekrar denenmeyecek.", d.detail.clone().unwrap_or_default())),
            (Kind::Suggest, _) => {
                notify(app, "Kota dolmak üzere", &format!("{what} ({}). Öneri sekmesinden {to}'a devredebilirsin.", d.reason));
                push_card(&state, Trigger::from(d));
                window::reveal(app);
            }
            (Kind::Warn, _) => {
                let why = if d.session_id.is_empty() { "" } else { " Devredilecek uygun hedef yok." };
                notify(app, "Kota dolmak üzere", &format!("{}: {}.{why}", d.from_label, d.reason));
                push_card(&state, Trigger::from(d));
            }
        }
    }
    if !decisions.is_empty() {
        let _ = app.emit("auto-handoff", &decisions.iter().map(|x| &x.1).collect::<Vec<_>>());
    }
    let pending = state.pending.lock().unwrap().clone();
    let _ = app.emit("triggers", &pending);
}

#[tauri::command]
fn auto_handoff_history() -> Vec<takip_core::autohandoff::Decision> {
    Store::open_default().map(|s| takip_core::autohandoff::history(&s, 10)).unwrap_or_default()
}

/// Kartları kullanıcının sırasına koyar (kompakt mod ve mobil görünüm de bunu kullanır).
fn sort_snapshot(snap: &mut Snapshot, s: &Settings) {
    takip_core::order::sort_cards(&mut snap.providers, |p| &p.profile_id, &s.card_order, &s.pinned_cards);
}

/// Tüm adaptörleri okur, SQLite'a yazar, devir kurallarını işler, arayüze "snapshot" yollar.
fn do_refresh(app: &AppHandle) -> Snapshot {
    let mut snap = takip_core::collect(Duration::hours(24));
    sort_snapshot(&mut snap, &Settings::load());
    match Store::open_default() {
        Ok(mut st) => {
            let _ = st.record_snapshot(&snap);
            let _ = st.ingest(Utc::now() - Duration::days(35));
            handle_triggers(app, &snap, &st);
            let settings = Settings::load();
            let rem = takip_core::reminder::evaluate(&snap, &settings, &st);
            send_notifications(app, &snap, &settings, &st, &rem);
            if !rem.is_empty() {
                let state = app.state::<AppState>();
                let mut all = state.reminders.lock().unwrap();
                all.extend(rem);
                let n = all.len();
                if n > 10 {
                    all.drain(..n - 10);
                }
                let _ = app.emit("reminders", &*all);
            }
        }
        Err(e) => eprintln!("store: {e}"),
    }
    *app.state::<AppState>().last.lock().unwrap() = Some(snap.clone());
    let _ = app.emit("snapshot", &snap);
    window::update_tray(app, &snap);

    // Cihazlar arası senkron (yapılandırılmış ve giriş yapılmışsa).
    let prev = app.state::<AppState>().sync.lock().unwrap().clone();
    let settings = Settings::load();
    let st = sync::run(&snap, settings.sync.as_ref(), &prev);
    *app.state::<AppState>().sync.lock().unwrap() = st.clone();
    let _ = app.emit("sync", &st);
    if st.signed_in && st.error.is_none() {
        process_handoffs(app, &settings, &st);
    }
    snap
}

/// Cihazlar arası devir kutusu: benden istenen paketleri hazırla, bana gelenleri moda göre işle.
fn process_handoffs(app: &AppHandle, settings: &Settings, st: &SyncStatus) {
    let Some(cfg) = settings.sync.as_ref() else { return };
    let Ok(client) = sync::Client::new(cfg) else { return };
    let Ok((requested, incoming)) = client.handoff_inbox() else { return };
    let dev_name = |id: &str| st.devices.iter().find(|d| d.id == id).map(|d| d.name.clone()).unwrap_or_else(|| "başka cihaz".into());

    // Diğer cihaz bu cihazdaki bir oturumu istedi: kullanıcı orada istediği için onay beklemeden hazırla.
    for h in requested {
        let to_label = format!("{} ({})", h.to_profile, dev_name(&h.to_device_id));
        let _ = client.fulfill_request(&h, &to_label);
    }

    let state = app.state::<AppState>();
    let mut fresh = vec![];
    {
        let mut seen = state.notified.lock().unwrap();
        for h in &incoming {
            if seen.insert(h.id.clone()) {
                fresh.push(h.clone());
            }
        }
    }
    for h in &fresh {
        let what = format!(
            "{} cihazından: {}",
            dev_name(&h.from_device_id),
            h.session_title.clone().unwrap_or_else(|| h.session_id.chars().take(8).collect())
        );
        if settings.handoff_mode == HandoffMode::Auto {
            match client.accept(h, "auto-remote") {
                Ok(_) => notify_tab(app, "Devir başlatıldı", &what, Tab::Devices),
                Err(e) => notify_tab(app, "Devir başarısız", &format!("{what}: {e}"), Tab::Devices),
            }
        } else {
            notify_tab(app, "Gelen devir", &format!("{what}. Widget'tan başlatabilirsiniz."), Tab::Devices);
            window::reveal(app);
        }
    }
    let waiting: Vec<RemoteHandoff> = if settings.handoff_mode == HandoffMode::Auto { vec![] } else { incoming };
    *state.incoming.lock().unwrap() = waiting.clone();
    let _ = app.emit("incoming", &waiting);
}

type R<T> = Result<T, String>;
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[tauri::command]
fn snapshot(state: tauri::State<AppState>) -> Option<Snapshot> {
    state.last.lock().unwrap().clone()
}

#[tauri::command]
async fn refresh(app: AppHandle) -> R<Snapshot> {
    tauri::async_runtime::spawn_blocking(move || do_refresh(&app)).await.map_err(err)
}

#[tauri::command]
fn get_settings() -> Settings {
    Settings::load()
}

#[tauri::command]
fn save_settings(app: AppHandle, mut settings: Settings) -> R<()> {
    let old = Settings::load();
    // Kart düzeni yalnız set_card_layout ile değişir; eski bir form kopyası ezmesin.
    settings.card_order = old.card_order.clone();
    settings.pinned_cards = old.pinned_cards.clone();
    settings.onboarded |= old.onboarded;
    settings.save().map_err(err)?;
    apply_always_on_top(&app, settings.always_on_top);
    if old.compact != settings.compact {
        window::set_compact(&app, settings.compact);
    } else if old.window_position != settings.window_position {
        window::place(&app);
    }
    if old.shortcut != settings.shortcut {
        window::apply_shortcut(&app, &settings.shortcut);
    }
    Ok(())
}

/// Kart sırasını (`visible`: ekrandaki kartların yeni sırası, değişmiyorsa boş) ve sabitleri kaydeder.
#[tauri::command]
fn set_card_layout(app: AppHandle, visible: Vec<String>, pinned: Vec<String>) -> R<Settings> {
    let mut s = Settings::load();
    s.card_order = takip_core::order::merge_order(&s.card_order, &visible);
    s.pinned_cards = pinned;
    s.save().map_err(err)?;
    let snap = app.state::<AppState>().last.lock().unwrap().as_mut().map(|snap| {
        sort_snapshot(snap, &s);
        snap.clone()
    });
    if let Some(snap) = snap {
        let _ = app.emit("snapshot", &snap);
    }
    Ok(s)
}

/// Kompakt modu kaydeder, pencereyi boyutlandırır ve arayüze bildirir.
fn switch_compact(app: &AppHandle, compact: bool) -> R<()> {
    let mut s = Settings::load();
    s.compact = compact;
    let saved = s.save().map_err(err);
    if saved.is_err() {
        s.compact = !compact;
    }
    window::set_compact(app, s.compact);
    let _ = app.emit("settings", &s);
    saved
}

#[tauri::command]
fn set_compact(app: AppHandle, compact: bool) -> R<()> {
    switch_compact(&app, compact)
}

/// Sihirbaz açılıp kapanırken yalnız görünümü değiştirir; ayar kaydedilmez.
#[tauri::command]
fn set_wizard(app: AppHandle, open: bool) {
    window::set_wizard(&app, open)
}

fn apply_always_on_top(app: &AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_always_on_top(on);
    }
    if let Some(item) = app.state::<window::WindowState>().top_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(on);
    }
}

#[tauri::command]
fn shortcut_error(state: tauri::State<window::WindowState>) -> Option<String> {
    state.shortcut_error.lock().unwrap().clone()
}

/// Onay penceresi açıkken "odak kaybında gizle" devre dışı kalır.
#[tauri::command]
fn set_modal(state: tauri::State<window::WindowState>, open: bool) {
    state.modal.store(open, std::sync::atomic::Ordering::SeqCst);
}

#[tauri::command]
async fn monthly_report(year: i32, month: u32) -> R<MonthlyReport> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = Store::open_default().map_err(err)?;
        report::monthly(&st, year, month).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Son 30 günün API eşdeğeri maliyeti (salt okuma).
#[tauri::command]
async fn cost_report() -> R<takip_core::cost::CostReport> {
    tauri::async_runtime::spawn_blocking(takip_core::collect_cost).await.map_err(err)
}

// ---- profiller ----

#[tauri::command]
fn list_profiles() -> Vec<Profile> {
    profiles::all()
}

#[tauri::command]
fn add_profile(provider: String, name: String) -> R<Profile> {
    profiles::add(&provider, &name).map_err(err)
}

/// Listeden çıkarır; dizini (giriş bilgileri) silmez, yolunu döndürür.
#[tauri::command]
fn remove_profile(id: String) -> R<Option<String>> {
    let mut s = Settings::load();
    s.default_profiles.retain(|_, v| *v != id);
    s.save().map_err(err)?;
    profiles::remove(&id).map(|p| p.map(|x| x.to_string_lossy().into())).map_err(err)
}

#[tauri::command]
fn set_default_profile(id: String) -> R<()> {
    let p = profiles::get(&id).ok_or("profil yok")?;
    let mut s = Settings::load();
    s.default_profiles.insert(p.provider, id);
    s.save().map_err(err)
}

/// Aracı bu profille yeni bir terminalde açar (ilk açılışta araç kendi girişini ister).
#[tauri::command]
fn launch_profile(id: String, cwd: Option<String>) -> R<()> {
    let p = profiles::get(&id).ok_or("profil yok")?;
    let prov = takip_core::providers::for_profile(&p).ok_or("adaptör yok")?;
    let dir = cwd.map(std::path::PathBuf::from).or_else(dirs_home);
    takip_core::launch::open_terminal(dir.as_deref(), &p.env(), &prov.launch_argv(None), &handoff::profile_label(&p))
        .map(|_| ())
        .map_err(err)
}

// ---- masaüstü uygulamaları (yerel süreç başlatır; mobil arayüzde yok) ----

#[tauri::command]
async fn desktop_apps() -> R<Vec<takip_core::desktop::AppInfo>> {
    tauri::async_runtime::spawn_blocking(takip_core::desktop::list).await.map_err(err)
}

/// Uygulamayı kapatıp profilin hesabıyla yeniden açar (kapanmayı birkaç saniye bekleyebilir).
#[tauri::command]
async fn desktop_switch(profile_id: String) -> R<takip_core::desktop::SwitchResult> {
    tauri::async_runtime::spawn_blocking(move || takip_core::desktop::switch_to(&profile_id).map_err(err)).await.map_err(err)?
}

fn dirs_home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(Into::into)
}

// ---- ilk kurulum ----

#[derive(Serialize)]
struct DetectedTool {
    provider: String,
    name: String,
    installed: bool,
    account: Option<takip_core::model::AccountInfo>,
}

/// Araçların varsayılan profilleri: kurulu mu, hangi hesap (kurulum sihirbazı).
#[tauri::command]
async fn detect_tools() -> R<Vec<DetectedTool>> {
    tauri::async_runtime::spawn_blocking(|| {
        ["claude_code", "codex", "gemini", "opencode", "antigravity"]
            .iter()
            .filter_map(|id| {
                let prof = Profile::default_for(id);
                let p = takip_core::providers::for_profile(&prof)?;
                let installed = p.detect();
                let account = installed.then(|| p.account()).flatten();
                Some(DetectedTool { provider: id.to_string(), name: p.name().into(), installed, account })
            })
            .collect()
    })
    .await
    .map_err(err)
}

// ---- devir ----

#[tauri::command]
fn pending_triggers(state: tauri::State<AppState>) -> Vec<Trigger> {
    state.pending.lock().unwrap().clone()
}

#[tauri::command]
fn dismiss_trigger(app: AppHandle, key: String) {
    let st = app.state::<AppState>();
    st.pending.lock().unwrap().retain(|t| t.key != key);
    let _ = app.emit("triggers", &*st.pending.lock().unwrap());
}

#[tauri::command]
async fn do_handoff(app: AppHandle, from_profile: String, session_id: String, to_profile: String, trigger_key: Option<String>) -> R<HandoffResult> {
    let a = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || local_handoff(&a, &from_profile, &session_id, &to_profile, "manual"))
        .await
        .map_err(err)??;
    if let Some(k) = trigger_key {
        dismiss_trigger(app, k);
    }
    Ok(r)
}

// ---- senkron ----

#[tauri::command]
fn sync_status(state: tauri::State<AppState>) -> SyncStatus {
    sync_status_inner(&state)
}

fn sync_status_inner(state: &AppState) -> SyncStatus {
    let mut st = state.sync.lock().unwrap().clone();
    let cfg = Settings::load().sync;
    st.configured = cfg.is_some();
    if let Some(c) = cfg {
        st.backend = c.backend;
        st.signed_in = c.backend != takip_core::settings::SyncBackend::Supabase || sync::load_session().is_some();
    } else {
        st.signed_in = false;
    }
    st.has_key = takip_core::crypto::has_key();
    st
}

/// Kaydetmeden bağlantıyı ve tabloları dener. Mobil arayüzde yok.
#[tauri::command]
async fn sync_test(cfg: SyncSettings) -> R<SyncCheck> {
    tauri::async_runtime::spawn_blocking(move || synccheck::test(&cfg)).await.map_err(err)
}

/// Postgres / SQL Server / MongoDB şemasını kurar (onayı arayüz sorar). Mobil arayüzde yok.
#[tauri::command]
async fn sync_install_schema(cfg: SyncSettings) -> R<SyncCheck> {
    tauri::async_runtime::spawn_blocking(move || synccheck::install_schema(&cfg)).await.map_err(err)
}

/// Senkron ayarını kaydeder; kendi sunucusunda bağlantıyı dener.
#[tauri::command]
async fn sync_configure(app: AppHandle, cfg: SyncSettings) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || {
        sync::Client::new(&cfg).map_err(err)?; // biçim / bağlantı kontrolü
        let mut s = Settings::load();
        let changed = s.sync.as_ref().map(|o| (o.backend, o.workspace.clone(), o.supabase_url.clone())) != Some((cfg.backend, cfg.workspace.clone(), cfg.supabase_url.clone()));
        s.sync = Some(cfg);
        s.save().map_err(err)?;
        if changed {
            // Farklı kullanıcı / çalışma alanı: eski şifreleme anahtarı geçersiz.
            let _ = takip_core::crypto::forget_key();
        }
        do_refresh(&app);
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Senkronu kapatır (ayar silinir; Supabase oturumu kapanır).
#[tauri::command]
fn sync_disable(app: AppHandle) -> R<()> {
    let mut s = Settings::load();
    s.sync = None;
    s.save().map_err(err)?;
    let _ = sync::sign_out();
    let st = app.state::<AppState>();
    *st.sync.lock().unwrap() = SyncStatus::default();
    let _ = app.emit("sync", &*st.sync.lock().unwrap());
    Ok(())
}

fn client() -> R<sync::Client> {
    let s = Settings::load();
    sync::Client::new(s.sync.as_ref().ok_or("senkron ayarlanmadı")?).map_err(err)
}

#[tauri::command]
async fn sync_send_code(email: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || client()?.send_code(&email).map_err(err)).await.map_err(err)?
}

#[tauri::command]
async fn sync_verify(app: AppHandle, email: String, code: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || {
        client()?.verify_code(&email, &code).map_err(err)?;
        do_refresh(&app);
        Ok(())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn sync_sign_out(app: AppHandle) -> R<()> {
    sync::sign_out().map_err(err)?;
    let st = app.state::<AppState>();
    *st.sync.lock().unwrap() = SyncStatus { configured: true, ..Default::default() };
    let _ = app.emit("sync", &*st.sync.lock().unwrap());
    Ok(())
}

/// Bir cihazı (ve kayıtlarını) buluttan siler. Cihaz hâlâ çalışıyorsa bir sonraki senkronda geri gelir.
#[tauri::command]
async fn sync_forget_device(id: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || client()?.forget_device(&id).map_err(err)).await.map_err(err)?
}

// ---- cihazlar arası devir ----

#[tauri::command]
async fn sync_set_passphrase(passphrase: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || client()?.set_passphrase(&passphrase).map_err(err)).await.map_err(err)?
}

fn remote_send_inner(app: &AppHandle, from_profile: &str, session_id: &str, to_device: &str, to_profile: &str, to_label: &str) -> R<()> {
    if to_device.is_empty() || to_profile.is_empty() {
        return Err("geçerli bir hedef seçilmedi".into());
    }
    guarded_handoff(
        app,
        from_profile,
        session_id,
        &format!("dev:{to_device}|{to_profile}"),
        to_label,
        || {
            let p = handoff::prepare(from_profile, session_id, to_label).map_err(err)?;
            client()?.send_handoff(&p, to_device, to_profile).map_err(err)
        },
        |_| "başka cihaza gönderildi".into(),
    )
}

#[tauri::command]
async fn remote_send(app: AppHandle, from_profile: String, session_id: String, to_device: String, to_profile: String, to_label: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || remote_send_inner(&app, &from_profile, &session_id, &to_device, &to_profile, &to_label))
        .await
        .map_err(err)?
}

#[tauri::command]
async fn remote_request(from_device: String, session: RemoteSession, to_profile: String) -> R<()> {
    tauri::async_runtime::spawn_blocking(move || client()?.request_handoff(&from_device, &session, &to_profile).map_err(err))
        .await
        .map_err(err)?
}

#[tauri::command]
fn incoming_handoffs(state: tauri::State<AppState>) -> Vec<RemoteHandoff> {
    state.incoming.lock().unwrap().clone()
}

#[tauri::command]
async fn incoming_respond(app: AppHandle, id: String, accept: bool) -> R<Option<HandoffResult>> {
    tauri::async_runtime::spawn_blocking(move || incoming_respond_inner(&app, &id, accept)).await.map_err(err)?
}

fn incoming_respond_inner(app: &AppHandle, id: &str, accept: bool) -> R<Option<HandoffResult>> {
    {
        let st = app.state::<AppState>();
        let h = st.incoming.lock().unwrap().iter().find(|h| h.id == id).cloned().ok_or("devir bulunamadı")?;
        let c = client()?;
        let res = if accept {
            Some(c.accept(&h, "remote").map_err(err)?)
        } else {
            c.update_handoff(&h.id, "rejected", None, None).map_err(err)?;
            None
        };
        st.incoming.lock().unwrap().retain(|x| x.id != id);
        let _ = app.emit("incoming", &*st.incoming.lock().unwrap());
        Ok(res)
    }
}

#[tauri::command]
fn set_account_note(id: String, note: String) -> R<()> {
    takip_core::profiles::set_account_note(&id, &note).map_err(err)
}

#[tauri::command]
fn bridge_token() -> R<String> {
    takip_core::bridge::token().map_err(err)
}

// ---- sohbetler ----

fn emit_chats(app: &AppHandle) {
    let st = app.state::<AppState>();
    let v = st.chats.lock().unwrap().clone();
    let _ = app.emit("chats", &v);
}

fn push_chat(app: &AppHandle, e: ChatEntry) {
    let st = app.state::<AppState>();
    {
        let mut v = st.chats.lock().unwrap();
        v.push(e);
        let n = v.len();
        if n > 100 {
            v.drain(..n - 100);
        }
    }
    emit_chats(app);
}

fn finish_chat(app: &AppHandle, id: &str, res: Result<String, String>) {
    let st = app.state::<AppState>();
    if let Some(e) = st.chats.lock().unwrap().iter_mut().find(|e| e.id == id) {
        e.pending = false;
        match res {
            Ok(o) => {
                e.ok = true;
                e.output = Some(o);
            }
            Err(x) => e.error = Some(x),
        }
    }
    emit_chats(app);
}

/// Bu cihazdaki sohbeti açar (terminalde devam / web adresi).
fn chat_open_inner(profile_id: &str, session_id: &str, cwd: Option<&str>) -> R<()> {
    takip_core::chat::open(profile_id, session_id, cwd).map_err(err)
}

/// Bu cihazdaki sohbete mesaj gönderir; yanıt "chats" olayıyla gelir. Kayıt kimliğini döndürür.
fn chat_send_inner(app: &AppHandle, profile_id: String, session_id: String, cwd: Option<String>, text: String, allow_edits: bool) -> R<String> {
    if text.trim().is_empty() {
        return Err("mesaj boş".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    push_chat(app, ChatEntry {
        id: id.clone(), session_id: session_id.clone(), profile_id: profile_id.clone(), device_id: None, kind: "message".into(),
        text: Some(text.clone()), pending: true, ok: false, output: None, error: None, at: Utc::now(),
    });
    let a = app.clone();
    let id2 = id.clone();
    std::thread::spawn(move || {
        let r = takip_core::chat::send(&profile_id, &session_id, cwd.as_deref(), &text, allow_edits).map_err(err);
        finish_chat(&a, &id2, r);
    });
    Ok(id)
}

/// Başka cihazdaki sohbete komut ("open" / "message") gönderir.
fn chat_remote_inner(app: &AppHandle, device: &str, session: RemoteSession, kind: &str, text: Option<String>, allow_edits: bool) -> R<String> {
    if kind == "message" && text.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Err("mesaj boş".into());
    }
    let id = client()?.send_command(device, &session, kind, text.as_deref(), allow_edits).map_err(err)?;
    push_chat(app, ChatEntry {
        id: id.clone(), session_id: session.session_id.clone(), profile_id: session.profile.clone(), device_id: Some(device.into()),
        kind: kind.into(), text, pending: true, ok: false, output: None, error: None, at: Utc::now(),
    });
    Ok(id)
}

#[tauri::command]
fn chat_open(profile_id: String, session_id: String, cwd: Option<String>) -> R<()> {
    chat_open_inner(&profile_id, &session_id, cwd.as_deref())
}

#[tauri::command]
fn chat_send(app: AppHandle, profile_id: String, session_id: String, cwd: Option<String>, text: String, allow_edits: bool) -> R<String> {
    chat_send_inner(&app, profile_id, session_id, cwd, text, allow_edits)
}

#[tauri::command]
async fn chat_remote(app: AppHandle, device: String, session: RemoteSession, kind: String, text: Option<String>, allow_edits: bool) -> R<String> {
    tauri::async_runtime::spawn_blocking(move || chat_remote_inner(&app, &device, session, &kind, text, allow_edits)).await.map_err(err)?
}

#[tauri::command]
fn chat_results(state: tauri::State<AppState>) -> Vec<ChatEntry> {
    state.chats.lock().unwrap().clone()
}

#[tauri::command]
fn reminders(state: tauri::State<AppState>) -> Vec<takip_core::reminder::Reminder> {
    state.reminders.lock().unwrap().clone()
}

/// "Öneri" sekmesi: son anlık görüntüden kural tabanlı öneriler (salt okuma).
fn advice_inner(state: &AppState) -> Vec<takip_core::advice::Advice> {
    let Some(snap) = state.last.lock().unwrap().clone() else { return vec![] };
    takip_core::collect_advice(&snap, &Settings::load())
}

#[tauri::command]
async fn get_advice(app: AppHandle) -> Vec<takip_core::advice::Advice> {
    advice_inner(&app.state::<AppState>())
}

/// Uzak komut kutusu: bana gelenleri çalıştır, gönderdiklerimin sonuçlarını al.
fn process_commands(app: &AppHandle) {
    let s = Settings::load();
    let Some(cfg) = s.sync.as_ref() else { return };
    if !takip_core::crypto::has_key() {
        return;
    }
    let Ok(c) = sync::Client::new(cfg) else { return };
    if let Ok(cmds) = c.commands_for_me() {
        for cmd in cmds {
            let st = app.state::<AppState>();
            if !st.running_cmds.lock().unwrap().insert(cmd.id.clone()) {
                continue;
            }
            let cfg = cfg.clone();
            let a = app.clone();
            std::thread::spawn(move || {
                if let Ok(c) = sync::Client::new(&cfg) {
                    takip_core::chat::run_remote(&c, &cmd);
                }
                a.state::<AppState>().running_cmds.lock().unwrap().remove(&cmd.id);
            });
        }
    }
    if let Ok(res) = c.take_command_results() {
        for r in res {
            finish_chat(app, &r.id, if r.ok { Ok(r.output.unwrap_or_default()) } else { Err(r.error.unwrap_or_else(|| "başarısız".into())) });
        }
    }
}

// ---- mobil erişim ----

#[tauri::command]
fn lan_info() -> lan::LanInfo {
    lan::info(None)
}

#[tauri::command]
fn lan_apply(app: AppHandle) -> lan::LanInfo {
    let e = lan::apply(&app).err();
    lan::info(e)
}

#[tauri::command]
fn lan_regenerate() -> lan::LanInfo {
    lan::regenerate_token();
    lan::info(None)
}

/// Mobil arayüzün (yerel ağ) çağırabildiği işlemler. Ayarlar, senkron bilgileri, profil silme,
/// eşleştirme anahtarları burada yoktur.
pub(crate) fn dispatch(app: &AppHandle, cmd: &str, a: &Value) -> R<Value> {
    let st = app.state::<AppState>();
    let s = |k: &str| a[k].as_str().map(String::from).ok_or_else(|| format!("{k} eksik"));
    let o = |k: &str| a[k].as_str().map(String::from);
    let j = |v: Result<Value, serde_json::Error>| v.map_err(err);
    match cmd {
        "snapshot" => j(serde_json::to_value(st.last.lock().unwrap().clone())),
        "refresh" => j(serde_json::to_value(do_refresh(app))),
        "list_profiles" => j(serde_json::to_value(profiles::all())),
        "get_settings" => {
            let mut set = Settings::load();
            if let Some(c) = set.sync.as_mut() {
                c.postgres_url.clear();
                c.mssql.password.clear();
                c.mssql.connection_string.clear();
                c.mongo.uri.clear();
                c.supabase_anon_key.clear();
            }
            j(serde_json::to_value(set))
        }
        "sync_status" => j(serde_json::to_value(sync_status_inner(&st))),
        "pending_triggers" => j(serde_json::to_value(st.pending.lock().unwrap().clone())),
        "dismiss_trigger" => {
            dismiss_trigger(app.clone(), s("key")?);
            Ok(Value::Null)
        }
        "do_handoff" => {
            let r = local_handoff(app, &s("fromProfile")?, &s("sessionId")?, &s("toProfile")?, "mobile")?;
            if let Some(k) = o("triggerKey") {
                dismiss_trigger(app.clone(), k);
            }
            j(serde_json::to_value(r))
        }
        "remote_send" => remote_send_inner(app, &s("fromProfile")?, &s("sessionId")?, &s("toDevice")?, &s("toProfile")?, &s("toLabel")?).map(|_| Value::Null),
        "remote_request" => {
            let sess: RemoteSession = serde_json::from_value(a["session"].clone()).map_err(err)?;
            client()?.request_handoff(&s("fromDevice")?, &sess, &s("toProfile")?).map_err(err).map(|_| Value::Null)
        }
        "incoming_handoffs" => j(serde_json::to_value(st.incoming.lock().unwrap().clone())),
        "incoming_respond" => j(serde_json::to_value(incoming_respond_inner(app, &s("id")?, a["accept"].as_bool().unwrap_or(false))?)),
        "chat_open" => chat_open_inner(&s("profileId")?, &s("sessionId")?, o("cwd").as_deref()).map(|_| Value::Null),
        "chat_send" => chat_send_inner(app, s("profileId")?, s("sessionId")?, o("cwd"), s("text")?, a["allowEdits"].as_bool().unwrap_or(false)).map(Value::from),
        "chat_remote" => {
            let sess: RemoteSession = serde_json::from_value(a["session"].clone()).map_err(err)?;
            chat_remote_inner(app, &s("device")?, sess, &s("kind")?, o("text"), a["allowEdits"].as_bool().unwrap_or(false)).map(Value::from)
        }
        "chat_results" => j(serde_json::to_value(st.chats.lock().unwrap().clone())),
        "reminders" => j(serde_json::to_value(st.reminders.lock().unwrap().clone())),
        "get_advice" => j(serde_json::to_value(advice_inner(&st))),
        // Salt okuma: devir geçmişi. Ayar değişikliği uzak arayüzde yok.
        "auto_handoff_history" => j(serde_json::to_value(auto_handoff_history())),
        "cost_report" => j(serde_json::to_value(takip_core::collect_cost())),
        "monthly_report" => {
            let store = Store::open_default().map_err(err)?;
            let r = report::monthly(&store, a["year"].as_i64().unwrap_or(2026) as i32, a["month"].as_u64().unwrap_or(1) as u32).map_err(err)?;
            j(serde_json::to_value(r))
        }
        "launch_profile" => launch_profile(s("id")?, o("cwd")).map(|_| Value::Null),
        "add_profile" => j(serde_json::to_value(profiles::add(&s("provider")?, &s("name")?).map_err(err)?)),
        "set_account_note" => takip_core::profiles::set_account_note(&s("id")?, &s("note")?).map_err(err).map(|_| Value::Null),
        _ => Err(json!("bu işlem mobil arayüzden yapılamaz; bilgisayardaki widget'ı kullanın").as_str().unwrap().to_string()),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // macOS: açılışta öndeki uygulamadan odağı alma.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(false);
    builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState::default())
        .manage(window::WindowState::default())
        .on_window_event(window::on_event)
        .invoke_handler(tauri::generate_handler![
            snapshot,
            refresh,
            get_settings,
            save_settings,
            monthly_report,
            cost_report,
            list_profiles,
            add_profile,
            remove_profile,
            set_default_profile,
            launch_profile,
            pending_triggers,
            dismiss_trigger,
            do_handoff,
            sync_status,
            sync_configure,
            sync_send_code,
            sync_verify,
            sync_sign_out,
            sync_forget_device,
            sync_set_passphrase,
            remote_send,
            remote_request,
            incoming_handoffs,
            incoming_respond,
            bridge_token,
            set_account_note,
            sync_disable,
            chat_open,
            chat_send,
            chat_remote,
            chat_results,
            reminders,
            auto_handoff_history,
            get_advice,
            test_notification,
            lan_info,
            lan_apply,
            lan_regenerate,
            desktop_apps,
            desktop_switch,
            shortcut_error,
            set_modal,
            set_compact,
            set_wizard,
            set_card_layout,
            detect_tools,
            sync_test,
            sync_install_schema
        ])
        .setup(|app| {
            // macOS: Dock'ta görünmesin, menü çubuğu uygulaması gibi davransın.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let s = Settings::load();
            let show = MenuItem::with_id(app, "toggle", "Göster / Gizle", true, None::<&str>)?;
            let top = CheckMenuItem::with_id(app, "top", "Her zaman üstte", true, s.always_on_top, None::<&str>)?;
            let compact = CheckMenuItem::with_id(app, "compact", "Kompakt mod", true, s.compact, None::<&str>)?;
            let refresh = MenuItem::with_id(app, "refresh", "Yenile", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Çıkış", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &compact, &top, &refresh, &quit])?;
            *app.state::<window::WindowState>().top_item.lock().unwrap() = Some(top);
            *app.state::<window::WindowState>().compact_item.lock().unwrap() = Some(compact);
            TrayIconBuilder::with_id(window::TRAY_ID)
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("TakipWidget")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "toggle" => window::toggle(app, None),
                    "top" => {
                        let mut s = Settings::load();
                        s.always_on_top = !s.always_on_top;
                        if let Err(e) = s.save() {
                            eprintln!("ayar: {e}");
                            s.always_on_top = !s.always_on_top;
                        }
                        apply_always_on_top(app, s.always_on_top);
                        let _ = app.emit("settings", &s);
                    }
                    "compact" => {
                        if let Err(e) = switch_compact(app, !Settings::load().compact) {
                            eprintln!("ayar: {e}");
                        }
                    }
                    "refresh" => {
                        let a = app.clone();
                        std::thread::spawn(move || do_refresh(&a));
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = e {
                        window::toggle(tray.app_handle(), Some(rect));
                    }
                })
                .build(app)?;

            // Bildirime tıklayınca widget açılır ve ilgili sekmeye gidilir. İlk bildirimden önce kaydedilmeli.
            let h1 = app.handle().clone();
            app.notification().on_action(move |a| {
                if a.action_id() != "tap" {
                    return;
                }
                let tab = Tab::from_id(a.notification().map_or(1, |n| n.id()));
                let h = h1.clone();
                let _ = h1.run_on_main_thread(move || {
                    window::open(&h);
                    let _ = h.emit("goto", tab.name());
                });
            })?;

            apply_always_on_top(app.handle(), s.always_on_top);
            window::restore(app.handle());
            window::apply_shortcut(app.handle(), &s.shortcut);

            // Tarayıcı eklentisi köprüsü (127.0.0.1).
            let h2 = app.handle().clone();
            if let Err(e) = takip_core::bridge::start(move |ev| match ev {
                takip_core::bridge::BridgeEvent::StateUpdated(_) => {
                    let a = h2.clone();
                    std::thread::spawn(move || do_refresh(&a));
                }
                takip_core::bridge::BridgeEvent::HandedOff { site, title, to } => {
                    notify(&h2, "Web sohbeti devredildi", &format!("{} → {to}: {}", takip_core::providers::web::site_name(&site), title.unwrap_or_default()));
                }
            }) {
                eprintln!("{e}");
            }

            // Mobil erişim (ayarda açıksa).
            if let Err(e) = lan::apply(app.handle()) {
                eprintln!("{e}");
            }

            // Uzak sohbet komutları için hızlı döngü.
            let h3 = app.handle().clone();
            std::thread::spawn(move || loop {
                process_commands(&h3);
                std::thread::sleep(std::time::Duration::from_secs(5));
            });

            // Arka plan yenileme döngüsü.
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                do_refresh(&handle);
                let secs = Settings::load().refresh_seconds.max(10);
                std::thread::sleep(std::time::Duration::from_secs(secs));
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("TakipWidget başlatılamadı");
}
