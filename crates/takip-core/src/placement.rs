//! Widget penceresinin ekrandaki yeri: saf hesaplar ve hatırlanan konum (`window.json`).
//!
//! Koordinatlar "genel birim"dedir: macOS'ta nokta, Windows/Linux'ta fiziksel piksel.

use crate::{model::Snapshot, settings::WindowPosition};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Köşeye yerleştirirken bırakılan boşluk (mantıksal piksel).
const MARGIN: f64 = 8.0;

/// Bir görünüm modunun boyut sınırları (mantıksal piksel). Pencereye de uygulanır:
/// böylece sistemin büyütme / döşeme hareketleri ekranı kaplayamaz.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub default: (u32, u32),
    pub min: (u32, u32),
    pub max: (u32, u32),
}

const WIDE: Limits = Limits { default: (340, 540), min: (280, 200), max: (800, 1200) };
const COMPACT: Limits = Limits { default: (360, 44), min: (200, 36), max: (600, 80) };

pub fn limits(compact: bool) -> Limits {
    if compact { COMPACT } else { WIDE }
}

impl Limits {
    /// Saklanmaya değer bir boyut mu? Büyütülmüş / ekranı kaplayan boyutlar değildir.
    pub fn allows(&self, (w, h): (u32, u32)) -> bool {
        (self.min.0..=self.max.0).contains(&w) && (self.min.1..=self.max.1).contains(&h)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct Screen {
    /// Ekranın tamamı.
    pub bounds: Area,
    /// Menü çubuğu / görev çubuğu dışındaki alan.
    pub work: Area,
    /// Mantıksal pikseli genel birime çeviren çarpan.
    pub unit: f64,
    /// Fiziksel pikseli genel birime çevirirken bölen.
    pub phys: f64,
}

/// Yalnızca kullanıcının yaptığı taşıma / boyutlandırma saklanır.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedWindow {
    pub pos: Option<(i32, i32)>,
    /// Mantıksal piksel.
    pub size: Option<(u32, u32)>,
    /// Kompakt moddaki boyut; geniş boyuttan ayrı hatırlanır.
    pub compact_size: Option<(u32, u32)>,
}

impl SavedWindow {
    fn path() -> std::path::PathBuf {
        crate::data_dir().join("window.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| serde_json::from_str::<Self>(&s).ok()).unwrap_or_default().sanitized()
    }
    /// Sınır dışı (bozuk) boyutları yok sayar. Böyle bir kayıtta konum da büyütmeden
    /// kalmadır (çalışma alanının köşesi), o yüzden o da atılır.
    pub fn sanitized(mut self) -> Self {
        let bad = |s: Option<(u32, u32)>, compact| s.is_some_and(|s| !limits(compact).allows(s));
        let (wide, compact) = (bad(self.size, false), bad(self.compact_size, true));
        if wide {
            self.size = None;
        }
        if compact {
            self.compact_size = None;
        }
        if wide || compact {
            self.pos = None;
        }
        self
    }
    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(crate::data_dir())?;
        std::fs::write(Self::path(), serde_json::to_string(self)?)?;
        Ok(())
    }
}

fn scaled(v: f64, f: f64) -> i32 {
    (v * f).round() as i32
}

/// Pencereyi alanın içinde tutar; sığmıyorsa sol/üst kenar görünür kalır.
fn clamp(v: i32, size: i32, start: i32, len: i32) -> i32 {
    v.min(start + len - size).max(start)
}

fn corner(s: &Screen, size: (u32, u32), bottom: bool) -> (i32, i32) {
    let (w, h, m) = (scaled(size.0 as f64, s.unit), scaled(size.1 as f64, s.unit), scaled(MARGIN, s.unit));
    let a = s.work;
    let x = clamp(a.x + a.w - w - m, w, a.x, a.w);
    let y = if bottom { a.y + a.h - h - m } else { a.y + m };
    (x, clamp(y, h, a.y, a.h))
}

/// Boyutu değişen pencereyi, sol üst köşesinin bulunduğu ekranın içine çeker.
pub fn fit(pos: (i32, i32), size: (u32, u32), screens: &[Screen]) -> Option<(i32, i32)> {
    let s = screens
        .iter()
        .find(|s| {
            let b = s.bounds;
            pos.0 >= b.x && pos.0 < b.x + b.w && pos.1 >= b.y && pos.1 < b.y + b.h
        })
        .or_else(|| screens.first())?;
    let (w, h, a) = (scaled(size.0 as f64, s.unit), scaled(size.1 as f64, s.unit), s.work);
    Some((clamp(pos.0, w, a.x, a.w), clamp(pos.1, h, a.y, a.h)))
}

/// Pencerenin tutulup sürüklenebilecek üst şeridi bağlı bir ekranda görünüyor mu?
pub fn reachable(pos: (i32, i32), width: u32, screens: &[Screen]) -> bool {
    screens.iter().any(|s| {
        let (w, a) = (scaled(width as f64, s.unit) as i64, s.work);
        let (x, y) = (pos.0 as i64, pos.1 as i64);
        let ox = (x + w).min((a.x + a.w) as i64) - x.max(a.x as i64);
        let oy = (y + scaled(40.0, s.unit) as i64).min((a.y + a.h) as i64) - y.max(a.y as i64);
        ox >= scaled(80.0, s.unit) as i64 && oy >= scaled(20.0, s.unit) as i64
    })
}

/// Açılıştaki (ya da ayar değiştiğindeki) konum. `screens[0]` birincil ekrandır.
/// `prefer_bottom`: görev çubuğu altta olan platformlar (Windows).
pub fn initial(
    pref: WindowPosition,
    saved: Option<(i32, i32)>,
    size: (u32, u32),
    screens: &[Screen],
    prefer_bottom: bool,
) -> Option<(i32, i32)> {
    let primary = screens.first()?;
    Some(match pref {
        WindowPosition::TopRight => corner(primary, size, false),
        WindowPosition::BottomRight => corner(primary, size, true),
        WindowPosition::Remember => match saved {
            Some(p) if reachable(p, size.0, screens) => p,
            _ => corner(primary, size, prefer_bottom),
        },
    })
}

/// Menü çubuğu / tepsi simgesine tıklanınca pencerenin yeri: simge ekranın üst
/// yarısındaysa hemen altı, değilse hemen üstü; yatayda simgeye ortalı.
/// `icon` fiziksel pikseldir (tepsi olayındaki gibi).
pub fn near_tray(icon: Area, size: (u32, u32), screens: &[Screen]) -> Option<(i32, i32)> {
    screens.iter().find_map(|s| {
        let i = Area {
            x: scaled(icon.x as f64, 1.0 / s.phys),
            y: scaled(icon.y as f64, 1.0 / s.phys),
            w: scaled(icon.w as f64, 1.0 / s.phys),
            h: scaled(icon.h as f64, 1.0 / s.phys),
        };
        let (cx, cy) = (i.x + i.w / 2, i.y + i.h / 2);
        let b = s.bounds;
        if cx < b.x || cx >= b.x + b.w || cy < b.y || cy >= b.y + b.h {
            return None;
        }
        let (w, h, a) = (scaled(size.0 as f64, s.unit), scaled(size.1 as f64, s.unit), s.work);
        let y = if cy < b.y + b.h / 2 { i.y + i.h } else { i.y - h };
        Some((clamp(cx - w / 2, w, a.x, a.w), clamp(y, h, a.y, a.h)))
    })
}

/// Tepside gösterilecek en kritik (en dolu) kota yüzdesi. Sıfırlanma zamanı geçmiş pencereler sayılmaz.
pub fn critical_percent(snap: &Snapshot, now: DateTime<Utc>) -> Option<f64> {
    snap.providers
        .iter()
        .flat_map(|p| &p.windows)
        .filter(|w| w.resets_at.map_or(true, |r| r > now))
        .filter_map(|w| w.used_percent)
        .max_by(f64::total_cmp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: i32, y: i32, w: i32, h: i32, top: i32, bottom: i32, scale: f64, mac: bool) -> Screen {
        Screen {
            bounds: Area { x, y, w, h },
            work: Area { x, y: y + top, w, h: h - top - bottom },
            unit: if mac { 1.0 } else { scale },
            phys: if mac { scale } else { 1.0 },
        }
    }

    const SIZE: (u32, u32) = (340, 540);

    #[test]
    fn default_corner_per_platform() {
        let mac = [screen(0, 0, 1440, 900, 25, 0, 2.0, true)];
        assert_eq!(initial(WindowPosition::Remember, None, SIZE, &mac, false), Some((1092, 33)));
        let win = [screen(0, 0, 1920, 1080, 0, 48, 1.0, false)];
        assert_eq!(initial(WindowPosition::Remember, None, SIZE, &win, true), Some((1572, 484)));
        assert_eq!(initial(WindowPosition::TopRight, Some((10, 10)), SIZE, &win, true), Some((1572, 8)));
    }

    #[test]
    fn saved_position_kept_only_when_on_a_screen() {
        let one = [screen(0, 0, 1440, 900, 25, 0, 2.0, true)];
        let two = [one[0], screen(1440, 0, 1920, 1080, 25, 0, 1.0, true)];
        let saved = Some((2000, 100));
        assert_eq!(initial(WindowPosition::Remember, saved, SIZE, &two, false), Some((2000, 100)));
        assert_eq!(initial(WindowPosition::Remember, saved, SIZE, &one, false), Some((1092, 33)));
        // Başlık ekranın üstünde kalmışsa tutulamaz.
        assert!(!reachable((100, -300), 340, &one));
        // Windows'un simge durumuna küçültülmüş pencere konumu.
        assert!(!reachable((-32000, -32000), 340, &one));
    }

    #[test]
    fn resized_window_is_pulled_back_on_screen() {
        let mac = [screen(0, 0, 1440, 900, 25, 0, 2.0, true)];
        // Alttaki mini çubuk genişletilince yukarı kayar.
        assert_eq!(fit((1080, 850), SIZE, &mac), Some((1080, 360)));
        assert_eq!(fit((100, 100), SIZE, &mac), Some((100, 100)));
    }

    #[test]
    fn old_window_file_is_still_read() {
        let w: SavedWindow = serde_json::from_str(r#"{"pos":[1,2],"size":[340,540]}"#).unwrap();
        assert_eq!((w.pos, w.size, w.compact_size), (Some((1, 2)), Some((340, 540)), None));
    }

    #[test]
    fn maximized_sizes_are_never_kept() {
        assert!(limits(true).allows((360, 44)) && limits(false).allows((340, 540)));
        assert!(!limits(true).allows((1680, 961)));
        assert!(!limits(true).allows((600, 81)) && !limits(true).allows((601, 80)));
        assert!(!limits(false).allows((1680, 961)));
        // Geniş boyut mini çubuğa, mini çubuk boyutu geniş moda yazılamaz.
        assert!(!limits(true).allows((340, 540)) && !limits(false).allows((360, 44)));
    }

    #[test]
    fn broken_window_file_falls_back_to_defaults() {
        let broken = SavedWindow { pos: Some((0, 30)), size: None, compact_size: Some((1680, 961)) };
        assert_eq!(broken.sanitized(), SavedWindow::default());
        let half = SavedWindow { pos: Some((0, 30)), size: Some((1680, 961)), compact_size: Some((400, 44)) };
        assert_eq!(half.sanitized(), SavedWindow { pos: None, size: None, compact_size: Some((400, 44)) });
        let good = SavedWindow { pos: Some((10, 20)), size: Some((340, 540)), compact_size: Some((360, 44)) };
        assert_eq!(good.sanitized(), good);
    }

    #[test]
    fn opens_under_or_over_the_tray_icon() {
        // macOS Retina: simge menü çubuğunda, fiziksel piksel gelir.
        let mac = [screen(0, 0, 1440, 900, 25, 0, 2.0, true)];
        assert_eq!(near_tray(Area { x: 2000, y: 0, w: 60, h: 48 }, SIZE, &mac), Some((845, 25)));
        // Sağ kenara yakın simge: ekranın içinde kalır.
        assert_eq!(near_tray(Area { x: 2800, y: 0, w: 60, h: 48 }, SIZE, &mac), Some((1100, 25)));
        // Windows: görev çubuğu altta, pencere simgenin üstünde.
        let win = [screen(0, 0, 1920, 1080, 0, 48, 1.0, false)];
        assert_eq!(near_tray(Area { x: 1600, y: 1040, w: 24, h: 40 }, SIZE, &win), Some((1442, 492)));
        // İkinci (solda, negatif koordinatlı) ekran.
        let two = [win[0], screen(-1280, 0, 1280, 800, 0, 40, 1.0, false)];
        assert_eq!(near_tray(Area { x: -300, y: 765, w: 24, h: 30 }, SIZE, &two), Some((-458, 220)));
        assert_eq!(near_tray(Area { x: 9000, y: 9000, w: 24, h: 24 }, SIZE, &two), None);
    }

    #[test]
    fn most_used_live_window_wins() {
        use crate::model::{LimitWindow, ProviderStatus, WindowKind};
        let now = Utc::now();
        let win = |pct: Option<f64>, resets: Option<DateTime<Utc>>| LimitWindow {
            provider: "codex".into(), account: None, kind: WindowKind::Weekly, label: None,
            used_percent: pct, tokens_used: None, resets_at: resets, source: "t".into(), observed_at: now,
        };
        let mut snap = Snapshot {
            device: "d".into(),
            taken_at: now,
            providers: vec![ProviderStatus {
                id: "codex".into(), name: "Codex".into(), profile_id: "codex:default".into(), profile_label: "v".into(),
                installed: true, account: None, sessions: vec![], error: None,
                windows: vec![win(Some(40.0), None), win(Some(87.0), Some(now + chrono::Duration::hours(1))), win(Some(99.0), Some(now - chrono::Duration::hours(1))), win(None, None)],
            }],
        };
        assert_eq!(critical_percent(&snap, now), Some(87.0));
        snap.providers[0].windows.clear();
        assert_eq!(critical_percent(&snap, now), None);
    }
}
