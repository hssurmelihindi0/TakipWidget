use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Kota eşiğe yaklaşınca ne yapılacağı.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum HandoffMode {
    /// Sadece widget'ta rozet; devir butonla yapılır.
    Manual,
    /// OS bildirimi + tek tıkla devir.
    #[default]
    Notify,
    /// Sormadan tercih sırasındaki sonraki araca devret.
    Auto,
}

/// Kota dolmak üzereyken aktif sohbet için ne yapılacağı (bkz. `autohandoff`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutoHandoffMode {
    Off,
    /// Bildirim + "Şimdi devret" kartı; devri kullanıcı başlatır.
    #[default]
    Suggest,
    /// Sormadan hedefi açar (kaynak oturum kapatılmaz).
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutoHandoffSettings {
    pub mode: AutoHandoffMode,
    /// Kullanım bu yüzdeye ulaşınca tetikle.
    pub threshold_percent: f64,
    /// ... ya da tüketim hızına göre kota bu kadar dakika içinde bitecekse (hangisi önce gelirse).
    pub minutes_left: u32,
    /// Hedef öncelik sırası: profil kimliği ("codex:is") ya da araç kimliği ("codex").
    /// Boşsa kotası en boş uygun profil seçilir.
    pub targets: Vec<String>,
}

impl Default for AutoHandoffSettings {
    fn default() -> Self {
        Self { mode: AutoHandoffMode::Suggest, threshold_percent: 90.0, minutes_left: 15, targets: vec![] }
    }
}

/// Pencerenin açılacağı yer.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WindowPosition {
    /// Kullanıcının bıraktığı yer; yoksa platformun köşesi.
    #[default]
    Remember,
    TopRight,
    BottomRight,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// İşletim sisteminin açık/koyu seçimini izle.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum FontSize {
    Small,
    #[default]
    Normal,
    Large,
}

/// Arka plan saydamlığının alt sınırı (%): daha düşüğü okunmuyor.
pub const MIN_OPACITY: u8 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Başka cihazdan gelen devirlerin onaysız başlatılması (`Auto`). Yerel kota devri `auto_handoff`'ta.
    pub handoff_mode: HandoffMode,
    /// Kota dolmak üzereyken otomatik devir / öneri.
    pub auto_handoff: AutoHandoffSettings,
    /// Bu yüzdeye ulaşınca uyar / devret.
    pub handoff_threshold: f64,
    /// Devir için araç tercih sırası.
    pub handoff_order: Vec<String>,
    pub refresh_seconds: u64,
    pub always_on_top: bool,
    pub window_position: WindowPosition,
    /// Tek satırlık mini çubuk görünümü.
    pub compact: bool,
    pub theme: Theme,
    pub font_size: FontSize,
    /// Pencere arka planının opaklığı (%60–100).
    pub opacity: u8,
    /// Pencere odağı kaybedince gizlensin.
    pub hide_on_blur: bool,
    /// Widget'ı göster/gizle genel kısayolu; boşsa kapalı.
    pub shortcut: String,
    /// Devirde hedef araç için kullanılacak profil (araç -> profil id).
    pub default_profiles: std::collections::HashMap<String, String>,
    /// Gemini CLI günlük istek limiti (yüzde hesaplamak için; plana göre değişir).
    pub gemini_daily_limit: Option<u32>,
    /// Cihazlar arası senkron (Supabase ya da kendi Postgres / SQL Server sunucunuz).
    pub sync: Option<SyncSettings>,
    /// Hesap e-postası / planı diğer cihazlarda görünsün mü?
    pub sync_account_details: bool,
    /// "Kota sıfırlanmadan önce hâlâ kullanılabilir hakkın var" uyarısı.
    pub reminder: UnusedReminder,
    /// Aynı ağdaki telefon / tabletten erişim.
    pub lan: LanSettings,
    /// Öneri kurallarının eşikleri.
    pub advice: AdviceSettings,
    /// İlk kurulum sihirbazı bitti ya da atlandı.
    pub onboarded: bool,
    /// Ana görünümdeki kartların sırası (profil kimlikleri).
    pub card_order: Vec<String>,
    /// Her zaman üstte duran kartlar.
    pub pinned_cards: Vec<String>,
    /// Masaüstü bildirimleri (bkz. `notifications`).
    pub notifications: NotificationSettings,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct QuietHours {
    pub enabled: bool,
    /// Yerel saatle gece yarısından bu yana dakika; bitiş başlangıçtan küçükse gece yarısını aşar.
    pub start_minute: u32,
    pub end_minute: u32,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self { enabled: false, start_minute: 23 * 60, end_minute: 8 * 60 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotificationSettings {
    /// Genel anahtar: kapalıyken hiçbir bildirim gösterilmez.
    pub enabled: bool,
    pub thresholds: bool,
    pub threshold_percents: Vec<u8>,
    pub reset: bool,
    pub context: bool,
    pub unused: bool,
    pub quiet: QuietHours,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self { enabled: true, thresholds: true, threshold_percents: vec![80, 95], reset: true, context: true, unused: true, quiet: Default::default() }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncBackend {
    #[default]
    Supabase,
    /// Doğrudan Postgres (ör. şirket ağında Docker).
    Postgres,
    /// Doğrudan Microsoft SQL Server.
    Mssql,
    /// MongoDB (Atlas ya da kendi sunucunuz).
    Mongo,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SyncSettings {
    pub backend: SyncBackend,
    pub supabase_url: String,
    pub supabase_anon_key: String,
    /// postgres://kullanici:parola@sunucu:5432/takip
    pub postgres_url: String,
    /// Aynı veritabanını paylaşan kişileri ayıran çalışma alanı adı (tüm cihazlarınızda aynı).
    pub workspace: String,
    pub mssql: MssqlSettings,
    pub mongo: MongoSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MongoSettings {
    /// mongodb://kullanici:parola@sunucu:27017 ya da mongodb+srv://…
    pub uri: String,
    /// Boşsa adresteki veritabanı, o da yoksa `takip`.
    pub database: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MssqlSettings {
    pub server: String,
    /// 0 = 1433.
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    /// Doluysa yukarıdaki alanların yerine kullanılır (ADO biçimi).
    pub connection_string: String,
    pub trust_server_certificate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReminderRule {
    pub enabled: bool,
    /// Sıfırlanmaya bu kadar dakika kala uyar.
    pub before_minutes: u32,
    /// En az bu kadar yüzde kullanılmadan kaldıysa uyar.
    pub min_remaining_percent: f64,
}

impl Default for ReminderRule {
    fn default() -> Self {
        Self { enabled: true, before_minutes: 60, min_remaining_percent: 40.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UnusedReminder {
    pub enabled: bool,
    pub five_hour: ReminderRule,
    pub weekly: ReminderRule,
}

impl Default for UnusedReminder {
    fn default() -> Self {
        Self {
            enabled: true,
            five_hour: ReminderRule { enabled: true, before_minutes: 60, min_remaining_percent: 40.0 },
            weekly: ReminderRule { enabled: true, before_minutes: 24 * 60, min_remaining_percent: 30.0 },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LanSettings {
    /// Varsayılan kapalı: açılınca ağdaki cihazlar eşleştirme anahtarıyla erişebilir.
    pub enabled: bool,
    pub port: u16,
}

impl Default for LanSettings {
    fn default() -> Self {
        Self { enabled: false, port: 47823 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AdviceSettings {
    /// Bağlam penceresinin bu yüzdesi dolunca "yeni sohbet aç" önerisi (bilgi).
    pub context_info_percent: f64,
    /// Bu yüzdede aynı öneri uyarıya döner.
    pub context_warn_percent: f64,
    /// Bir sohbet son 24 saatte bu kadar token harcadıysa öner.
    pub heavy_session_tokens: u64,
    /// Bir sohbet son 24 saatteki toplamın bu yüzdesinden fazlasını harcadıysa öner.
    pub heavy_session_share_percent: f64,
}

impl Default for AdviceSettings {
    fn default() -> Self {
        Self { context_info_percent: 60.0, context_warn_percent: 80.0, heavy_session_tokens: 20_000_000, heavy_session_share_percent: 40.0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            handoff_mode: HandoffMode::Notify,
            auto_handoff: Default::default(),
            handoff_threshold: 90.0,
            handoff_order: vec!["claude_code".into(), "codex".into(), "antigravity".into(), "gemini".into(), "opencode".into()],
            refresh_seconds: 30,
            always_on_top: false,
            window_position: Default::default(),
            compact: false,
            theme: Default::default(),
            font_size: Default::default(),
            opacity: 100,
            hide_on_blur: true,
            shortcut: if cfg!(target_os = "macos") { "Cmd+Shift+K" } else { "Ctrl+Shift+K" }.into(),
            default_profiles: Default::default(),
            gemini_daily_limit: None,
            sync: None,
            sync_account_details: true,
            reminder: Default::default(),
            lan: Default::default(),
            advice: Default::default(),
            onboarded: false,
            card_order: vec![],
            pinned_cards: vec![],
            notifications: Default::default(),
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        crate::data_dir().join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| Self::parse(&s)).unwrap_or_default()
    }
    fn parse(json: &str) -> Option<Self> {
        let mut s: Self = serde_json::from_str(json).ok()?;
        // Eski dosya: yerel devir ayarı yoktu; eşiği taşı. Eski "auto"nun anlamı farklıydı (pencere başına,
        // oturumdan bağımsız): onaysız devre dönüşmesin, her zaman öneri.
        let has_auto = serde_json::from_str::<serde_json::Value>(json).ok().is_some_and(|v| v.get("auto_handoff").is_some());
        if !has_auto {
            s.auto_handoff.threshold_percent = s.handoff_threshold;
            s.auto_handoff.mode = AutoHandoffMode::Suggest;
        }
        s.opacity = s.opacity.clamp(MIN_OPACITY, 100);
        Some(s)
    }
    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(crate::data_dir())?;
        std::fs::write(Self::path(), serde_json::to_string_pretty(self)?)?;
        // Veritabanı parolası içerebilir.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(Self::path(), std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mongo_sync_settings_round_trip_and_old_files_still_load() {
        let old: SyncSettings = serde_json::from_str(r#"{"backend":"postgres","postgres_url":"postgres://x","workspace":"w"}"#).unwrap();
        assert!(old.backend == SyncBackend::Postgres && old.mongo.uri.is_empty() && old.mongo.database.is_empty());
        let cfg = SyncSettings {
            backend: SyncBackend::Mongo,
            mongo: MongoSettings { uri: "mongodb://h:27017".into(), database: "d".into() },
            ..Default::default()
        };
        let json = serde_json::to_value(&cfg).unwrap();
        assert_eq!(json["backend"], "mongo");
        let back: SyncSettings = serde_json::from_value(json).unwrap();
        assert_eq!((back.backend, back.mongo.uri.as_str(), back.mongo.database.as_str()), (SyncBackend::Mongo, "mongodb://h:27017", "d"));
    }

    #[test]
    fn appearance_defaults() {
        let s = Settings::default();
        assert!(!s.compact);
        assert_eq!((s.theme, s.font_size, s.opacity), (Theme::System, FontSize::Normal, 100));
    }

    #[test]
    fn old_settings_file_keeps_values_and_gets_new_defaults() {
        let s = Settings::parse(r#"{"always_on_top": true, "refresh_seconds": 45, "window_position": "top_right"}"#).unwrap();
        assert!(s.always_on_top && !s.compact);
        assert_eq!((s.refresh_seconds, s.window_position), (45, WindowPosition::TopRight));
        assert_eq!((s.theme, s.font_size, s.opacity), (Theme::System, FontSize::Normal, 100));
    }

    #[test]
    fn auto_handoff_defaults_to_suggest_and_migrates_old_files() {
        assert_eq!(Settings::default().auto_handoff.mode, AutoHandoffMode::Suggest);
        // Gerçek kullanıcının dosyasına benzer: notify -> suggest (kendiliğinden devretmez).
        let s = Settings::parse(r#"{"handoff_mode": "notify", "handoff_threshold": 85.0}"#).unwrap();
        assert_eq!((s.auto_handoff.mode, s.auto_handoff.threshold_percent), (AutoHandoffMode::Suggest, 85.0));
        assert_eq!(Settings::parse("{}").unwrap().auto_handoff.mode, AutoHandoffMode::Suggest);
        assert_eq!(Settings::parse(r#"{"handoff_mode": "manual"}"#).unwrap().auto_handoff.mode, AutoHandoffMode::Suggest);
        // Eski "auto" bile onaysız yeni otomatik devre dönüşmez.
        assert_eq!(Settings::parse(r#"{"handoff_mode": "auto"}"#).unwrap().auto_handoff.mode, AutoHandoffMode::Suggest);
        // Yeni alan varsa eskisi onu ezmez.
        let s = Settings::parse(r#"{"handoff_mode": "auto", "auto_handoff": {"mode": "off"}}"#).unwrap();
        assert_eq!((s.auto_handoff.mode, s.auto_handoff.minutes_left), (AutoHandoffMode::Off, 15));
    }

    #[test]
    fn appearance_is_read_and_opacity_clamped() {
        let s = Settings::parse(r#"{"compact": true, "theme": "light", "font_size": "large", "opacity": 10}"#).unwrap();
        assert!(s.compact);
        assert_eq!((s.theme, s.font_size, s.opacity), (Theme::Light, FontSize::Large, MIN_OPACITY));
        assert_eq!(Settings::parse(r#"{"opacity": 200}"#).unwrap().opacity, 100);
    }
}
