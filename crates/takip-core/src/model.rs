use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Bir profilde oturum açmış hesabın bilgileri (yalnızca giriş anahtarı içermeyen dosyalardan okunur).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AccountInfo {
    pub email: Option<String>,
    pub name: Option<String>,
    /// Abonelik / plan ("Max", "Plus", "Google AI Pro"...)
    pub plan: Option<String>,
    pub org: Option<String>,
    /// Giriş türü ("Claude aboneliği", "ChatGPT girişi", "API anahtarı"...)
    pub auth: Option<String>,
    /// Kısa hesap kimliği (e-posta okunamıyorsa ayırt etmek için).
    pub account_id: Option<String>,
    /// Ek ayrıntılar (kredi, sınır kademesi...).
    #[serde(default)]
    pub details: Vec<(String, String)>,
    /// Kullanıcının elle yazdığı not / e-posta.
    pub note: Option<String>,
}

/// Kota penceresinin türü.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    FiveHour,
    Weekly,
    Daily,
    Other,
}

impl WindowKind {
    pub fn from_minutes(m: i64) -> Self {
        match m {
            300 => Self::FiveHour,
            10080 => Self::Weekly,
            1440 => Self::Daily,
            _ => Self::Other,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FiveHour => "five_hour",
            Self::Weekly => "weekly",
            Self::Daily => "daily",
            Self::Other => "other",
        }
    }
}

/// Bir aracın tek bir kota penceresinin anlık durumu.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitWindow {
    pub provider: String,
    /// Hesap/profil kimliği (biliniyorsa).
    pub account: Option<String>,
    pub kind: WindowKind,
    /// Pencerenin kapsadığı modeller vb. (ör. Antigravity'de model grubu).
    #[serde(default)]
    pub label: Option<String>,
    /// 0-100 arası kullanılan yüzde (araç bildiriyorsa).
    pub used_percent: Option<f64>,
    /// Bu pencerede harcanan token (yüzde yoksa gösterilir).
    pub tokens_used: Option<u64>,
    pub resets_at: Option<DateTime<Utc>>,
    /// Verinin nereden geldiği: "codex-log", "claude-statusline", "claude-log-estimate"...
    pub source: String,
    pub observed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub provider: String,
    pub id: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    /// "cli", "desktop", "vscode"...
    pub origin: Option<String>,
    pub model: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_activity: Option<DateTime<Utc>>,
    pub active: bool,
}

/// Tek bir model çağrısının token kullanımı (aylık analiz için).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenEvent {
    pub provider: String,
    /// Tekrar okumada çift kaydı önleyen benzersiz anahtar.
    pub key: String,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub cwd: Option<String>,
    pub ts: DateTime<Utc>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Alt ajan (yan zincir) çağrısı: harcamaya sayılır, sohbetin bağlam boyutunu göstermez.
    #[serde(default)]
    pub sidechain: bool,
    /// `cache_write` içindeki 1 saatlik önbellek yazımı (fiyatı farklı; DB'ye yazılmaz).
    #[serde(default)]
    pub cache_write_1h: u64,
    /// Hızlı kip çağrısı (fiyatı farklı; DB'ye yazılmaz).
    #[serde(default)]
    pub fast: bool,
}

impl TokenEvent {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// Sohbetten tek bir mesaj.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    /// "user" | "assistant"
    pub role: String,
    pub text: String,
    pub ts: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderStatus {
    /// Araç kimliği ("codex"...)
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub profile_label: String,
    pub installed: bool,
    #[serde(default)]
    pub account: Option<AccountInfo>,
    pub windows: Vec<LimitWindow>,
    pub sessions: Vec<SessionInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub device: String,
    pub taken_at: DateTime<Utc>,
    pub providers: Vec<ProviderStatus>,
}
