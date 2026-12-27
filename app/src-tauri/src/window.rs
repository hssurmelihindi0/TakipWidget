//! Pencerenin yerleşimi, göster/gizle, genel kısayol ve tepsi yazısı.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};
use takip_core::{
    model::Snapshot,
    placement::{self, Area, SavedWindow, Screen},
    settings::{Settings, WindowPosition},
};
use tauri::{menu::CheckMenuItem, AppHandle, LogicalSize, Manager, Monitor, PhysicalPosition, Position, Rect, WebviewWindow, WindowEvent, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

pub const TRAY_ID: &str = "main";

#[derive(Default)]
pub struct WindowState {
    saved: Mutex<SavedWindow>,
    /// Konumu / boyutu biz değiştirdiğimizde gelen olaylar kullanıcı hareketi sayılmaz.
    placed_at: Mutex<Option<Instant>>,
    blurred_at: Mutex<Option<Instant>>,
    /// Odak kaybı yüzünden en son ne zaman gizlendi (tepsi tıklaması hemen geri açmasın).
    blur_hid_at: Mutex<Option<Instant>>,
    /// Onay penceresi açıkken odak kaybında gizleme.
    pub modal: AtomicBool,
    pub shortcut_error: Mutex<Option<String>>,
    pub top_item: Mutex<Option<CheckMenuItem<Wry>>>,
    pub compact_item: Mutex<Option<CheckMenuItem<Wry>>>,
    /// Boyut olayları hangi kayda (geniş / kompakt) yazılacak.
    compact: AtomicBool,
    /// Kurulum sihirbazı açık: kompakt ayarı değişmeden pencere geçici olarak geniş durur.
    wizard: AtomicBool,
}

fn recent(t: &Mutex<Option<Instant>>, ms: u64) -> bool {
    t.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_millis(ms))
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn screen(m: &Monitor) -> Screen {
    let mac = cfg!(target_os = "macos");
    let phys = if mac { m.scale_factor() } else { 1.0 };
    let area = |x: i32, y: i32, w: u32, h: u32| Area {
        x: (x as f64 / phys).round() as i32,
        y: (y as f64 / phys).round() as i32,
        w: (w as f64 / phys).round() as i32,
        h: (h as f64 / phys).round() as i32,
    };
    let (p, s, work) = (m.position(), m.size(), m.work_area());
    Screen {
        bounds: area(p.x, p.y, s.width, s.height),
        work: area(work.position.x, work.position.y, work.size.width, work.size.height),
        unit: if mac { 1.0 } else { m.scale_factor() },
        phys,
    }
}

/// Birincil ekran başta olacak şekilde bağlı ekranlar.
fn screens(w: &WebviewWindow) -> Vec<Screen> {
    let primary = w.primary_monitor().ok().flatten().map(|m| *m.position());
    let mut all = w.available_monitors().unwrap_or_default();
    all.sort_by_key(|m| Some(*m.position()) != primary);
    all.iter().map(screen).collect()
}

fn logical_size(w: &WebviewWindow) -> (u32, u32) {
    let f = w.scale_factor().unwrap_or(1.0);
    let s = w.outer_size().unwrap_or_default().to_logical::<u32>(f);
    (s.width, s.height)
}

fn global_position(w: &WebviewWindow, p: PhysicalPosition<i32>) -> (i32, i32) {
    if cfg!(target_os = "macos") {
        let l = p.to_logical::<i32>(w.scale_factor().unwrap_or(1.0));
        (l.x, l.y)
    } else {
        (p.x, p.y)
    }
}

fn move_to(app: &AppHandle, w: &WebviewWindow, (x, y): (i32, i32)) {
    *app.state::<WindowState>().placed_at.lock().unwrap() = Some(Instant::now());
    let pos = if cfg!(target_os = "macos") {
        Position::Logical(tauri::LogicalPosition::new(x as f64, y as f64))
    } else {
        Position::Physical(PhysicalPosition::new(x, y))
    };
    let _ = w.set_position(pos);
}

/// Ayardaki varsayılan / hatırlanan konuma taşır.
pub fn place(app: &AppHandle) {
    let Some(w) = main_window(app) else { return };
    place_sized(app, &w, logical_size(&w));
}

fn place_sized(app: &AppHandle, w: &WebviewWindow, size: (u32, u32)) {
    let saved = app.state::<WindowState>().saved.lock().unwrap().pos;
    let pos = placement::initial(Settings::load().window_position, saved, size, &screens(w), cfg!(windows));
    if let Some(p) = pos {
        move_to(app, w, p);
    }
}

/// Moda ait hatırlanan (yoksa varsayılan) boyutu uygular ve döndürür.
fn resize(app: &AppHandle, w: &WebviewWindow, compact: bool) -> (u32, u32) {
    let st = app.state::<WindowState>();
    let saved = *st.saved.lock().unwrap();
    let limits = placement::limits(compact);
    let size = if compact { saved.compact_size } else { saved.size }.unwrap_or(limits.default);
    st.compact.store(compact, Ordering::SeqCst);
    *st.placed_at.lock().unwrap() = Some(Instant::now());
    if w.is_maximized().unwrap_or(false) {
        let _ = w.unmaximize();
    }
    // Önceki modun üst sınırı yeni boyutu kısmasın diye önce kaldırılır.
    let _ = w.set_max_size(None::<LogicalSize<u32>>);
    let _ = w.set_min_size(Some(LogicalSize::new(limits.min.0, limits.min.1)));
    let _ = w.set_size(LogicalSize::new(size.0, size.1));
    let _ = w.set_max_size(Some(LogicalSize::new(limits.max.0, limits.max.1)));
    size
}

fn check_compact_item(app: &AppHandle, on: bool) {
    if let Some(item) = app.state::<WindowState>().compact_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(on);
    }
}

/// Geniş ↔ kompakt geçişi. Köşe ayarı seçiliyse köşede kalır; değilse yerinde kalıp ekrana sığdırılır.
pub fn set_compact(app: &AppHandle, compact: bool) {
    check_compact_item(app, compact);
    // Sihirbaz açıkken görünüm değişmez; kapanınca kayıtlı ayar uygulanır.
    if !app.state::<WindowState>().wizard.load(Ordering::SeqCst) {
        show_mode(app, compact);
    }
}

/// Sihirbaz mini çubuğa sığmaz: açıkken geniş görünüm, kapanınca kullanıcının modu.
pub fn set_wizard(app: &AppHandle, open: bool) {
    if app.state::<WindowState>().wizard.swap(open, Ordering::SeqCst) == open {
        return;
    }
    let compact = Settings::load().compact;
    if compact {
        show_mode(app, !open);
    }
}

fn show_mode(app: &AppHandle, compact: bool) {
    let Some(w) = main_window(app) else { return };
    let before = w.outer_position().ok().map(|p| global_position(&w, p));
    let size = resize(app, &w, compact);
    match (Settings::load().window_position, before) {
        (WindowPosition::Remember, Some(p)) => {
            if let Some(p) = placement::fit(p, size, &screens(&w)) {
                move_to(app, &w, p);
            }
        }
        _ => place_sized(app, &w, size),
    }
}

/// Açılış: hatırlanan mod, boyut ve konum. Odak alınmaz.
pub fn restore(app: &AppHandle) {
    let saved = SavedWindow::load();
    *app.state::<WindowState>().saved.lock().unwrap() = saved;
    let compact = Settings::load().compact;
    check_compact_item(app, compact);
    let Some(w) = main_window(app) else { return };
    // Kayıt yoksa da çağrılır: boyut sınırları pencereye baştan uygulanmalı.
    let size = resize(app, &w, compact);
    place_sized(app, &w, size);
}

/// Kullanıcı istemeden (uyarı, gelen devir) görünür yapar; odak istemez, yerini değiştirmez.
pub fn reveal(app: &AppHandle) {
    let Some(w) = main_window(app) else { return };
    if !w.is_visible().unwrap_or(false) {
        ensure_reachable(app, &w);
        let _ = w.show();
    }
}

/// Kullanıcı bildirime tıkladı: görünür yap ve öne getir; yerini değiştirmez.
pub fn open(app: &AppHandle) {
    let Some(w) = main_window(app) else { return };
    ensure_reachable(app, &w);
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
}

fn ensure_reachable(app: &AppHandle, w: &WebviewWindow) {
    let Ok(p) = w.outer_position() else { return };
    if !placement::reachable(global_position(w, p), logical_size(w).0, &screens(w)) {
        place(app);
    }
}

/// Göster / gizle. `tray`: tepsi simgesinin yeri; verilirse pencere onun yanında açılır.
/// Görünür ama başka pencerenin arkasında kalmışsa gizlemek yerine öne getirir.
pub fn toggle(app: &AppHandle, tray: Option<Rect>) {
    let Some(w) = main_window(app) else { return };
    let st = app.state::<WindowState>();
    if recent(&st.blur_hid_at, 500) && tray.is_some() {
        return;
    }
    let in_front = w.is_focused().unwrap_or(false)
        || (tray.is_some() && recent(&st.blurred_at, 500))
        || w.is_always_on_top().unwrap_or(false);
    if w.is_visible().unwrap_or(false) && in_front {
        let _ = w.hide();
        return;
    }
    match tray {
        Some(r) => {
            let p = r.position.to_physical::<i32>(1.0);
            let s = r.size.to_physical::<u32>(1.0);
            let icon = Area { x: p.x, y: p.y, w: s.width as i32, h: s.height as i32 };
            match placement::near_tray(icon, logical_size(&w), &screens(&w)) {
                Some(pos) => move_to(app, &w, pos),
                None => ensure_reachable(app, &w),
            }
        }
        None => ensure_reachable(app, &w),
    }
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
}

pub fn on_event(w: &tauri::Window, e: &WindowEvent) {
    if w.label() != "main" {
        return;
    }
    let app = w.app_handle();
    let st = app.state::<WindowState>();
    let Some(ww) = main_window(app) else { return };
    let user_change = || {
        !recent(&st.placed_at, 700) && ww.is_visible().unwrap_or(false) && !ww.is_minimized().unwrap_or(false)
    };
    match e {
        WindowEvent::Moved(p) if user_change() => {
            let pos = global_position(&ww, *p);
            let size = logical_size(&ww);
            if placement::limits(st.compact.load(Ordering::SeqCst)).allows(size) && placement::reachable(pos, size.0, &screens(&ww)) {
                let mut s = st.saved.lock().unwrap();
                s.pos = Some(pos);
                let _ = s.save();
            }
        }
        WindowEvent::Resized(_) if user_change() => {
            let (compact, size) = (st.compact.load(Ordering::SeqCst), logical_size(&ww));
            if placement::limits(compact).allows(size) {
                let mut s = st.saved.lock().unwrap();
                if compact {
                    s.compact_size = Some(size);
                } else {
                    s.size = Some(size);
                }
                let _ = s.save();
            }
        }
        WindowEvent::Focused(false) => {
            *st.blurred_at.lock().unwrap() = Some(Instant::now());
            // Mini çubuk (kompakt) sürekli görünür kalmak için var; yalnız geniş görünüm gizlenir.
            let s = Settings::load();
            if s.hide_on_blur && !s.compact && !st.modal.load(Ordering::SeqCst) && ww.is_visible().unwrap_or(false) {
                *st.blur_hid_at.lock().unwrap() = Some(Instant::now());
                let _ = ww.hide();
            }
        }
        _ => {}
    }
}

/// Ayardaki genel kısayolu (yeniden) kaydeder. Hata uygulamayı durdurmaz; ayar ekranında görünür.
pub fn apply_shortcut(app: &AppHandle, text: &str) {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let text = text.trim();
    let result = if text.is_empty() {
        Ok(())
    } else {
        text.parse::<Shortcut>().map_err(|e| format!("Kısayol anlaşılamadı: {e}")).and_then(|sc| {
            if !sc.mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER) {
                return Err("Kısayolda Ctrl, Alt ya da Cmd bulunmalı.".into());
            }
            gs.on_shortcut(sc, |app, _, ev| {
                if ev.state == ShortcutState::Pressed {
                    toggle(app, None);
                }
            })
            .map_err(|e| format!("Kısayol kaydedilemedi (başka uygulama kullanıyor olabilir): {e}"))
        })
    };
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    *app.state::<WindowState>().shortcut_error.lock().unwrap() = result.err();
}

/// Tepsi simgesinin yanında / ipucunda en kritik kota yüzdesi.
pub fn update_tray(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let pct = placement::critical_percent(snap, chrono::Utc::now()).map(|p| format!("%{p:.0}"));
    // Boş dize: macOS'ta `None` eski yazıyı silmiyor.
    let _ = tray.set_title(Some(pct.clone().unwrap_or_default()));
    let tip = match pct {
        Some(p) => format!("TakipWidget · en dolu kota {p}"),
        None => "TakipWidget".into(),
    };
    let _ = tray.set_tooltip(Some(tip));
}
