//! Hesap profilleri.
//!
//! Kimlik dosyalarının üstüne yazmak yerine her hesap kendi ayar dizininde yaşar ve araç o dizini
//! gösteren ortam değişkeniyle başlatılır. "default" profili aracın normal dizinidir.
//!
//! | Araç        | Değişken                | Profil dizininde okunan yer        |
//! |-------------|-------------------------|------------------------------------|
//! | claude_code | CLAUDE_CONFIG_DIR=dir   | dir/projects, dir/sessions         |
//! | codex       | CODEX_HOME=dir          | dir/sessions                       |
//! | gemini      | HOME / USERPROFILE=dir  | dir/.gemini                        |
//! | opencode    | XDG_DATA_HOME=dir       | dir/opencode/storage               |

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PROVIDERS: &[&str] = &["claude_code", "codex", "gemini", "opencode", "antigravity", "claude_web", "chatgpt_web", "gemini_web"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    /// "<provider>:<name>"
    pub id: String,
    pub provider: String,
    pub name: String,
    /// `None` = aracın varsayılan dizini.
    pub home: Option<PathBuf>,
}

impl Profile {
    pub fn default_for(provider: &str) -> Self {
        Self { id: format!("{provider}:default"), provider: provider.into(), name: "default".into(), home: None }
    }
    pub fn is_default(&self) -> bool {
        self.home.is_none()
    }
    /// Ekranda gösterilecek ad.
    pub fn label(&self) -> String {
        if self.is_default() { "varsayılan".into() } else { self.name.clone() }
    }

    /// Bu profille aracı başlatırken verilecek ortam değişkenleri.
    pub fn env(&self) -> Vec<(String, String)> {
        let Some(h) = &self.home else { return vec![] };
        let h = h.to_string_lossy().to_string();
        match self.provider.as_str() {
            "claude_code" => vec![("CLAUDE_CONFIG_DIR".into(), h)],
            "codex" => vec![("CODEX_HOME".into(), h)],
            "gemini" => vec![("HOME".into(), h.clone()), ("USERPROFILE".into(), h)],
            "opencode" => vec![("XDG_DATA_HOME".into(), h)],
            _ => vec![],
        }
    }

    /// Adaptörün okuyacağı kök dizin.
    pub fn data_root(&self) -> PathBuf {
        let home = dirs::home_dir().unwrap_or_default();
        match (self.provider.as_str(), &self.home) {
            ("claude_code", Some(h)) | ("codex", Some(h)) => h.clone(),
            ("claude_code", None) => std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).unwrap_or(home.join(".claude")),
            ("codex", None) => std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or(home.join(".codex")),
            ("gemini", h) | ("antigravity", h) => h.clone().unwrap_or(home).join(".gemini"),
            ("opencode", Some(h)) => h.join("opencode"),
            ("opencode", None) => std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or(home.join(".local").join("share"))
                .join("opencode"),
            _ => home,
        }
    }
}

fn path_in(base: &Path) -> PathBuf {
    base.join("profiles.json")
}

/// Kullanıcının eklediği profiller (varsayılanlar hariç).
fn load_custom_in(base: &Path) -> Vec<Profile> {
    std::fs::read_to_string(path_in(base)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn load_custom() -> Vec<Profile> {
    load_custom_in(&crate::data_dir())
}

fn save_custom_in(base: &Path, v: &[Profile]) -> Result<()> {
    std::fs::create_dir_all(base)?;
    std::fs::write(path_in(base), serde_json::to_string_pretty(v)?)?;
    Ok(())
}

/// Tüm profiller: her araç için varsayılan + eklenenler.
pub fn all() -> Vec<Profile> {
    let mut v: Vec<Profile> = PROVIDERS.iter().map(|p| Profile::default_for(p)).collect();
    v.extend(load_custom());
    v
}

pub fn get(id: &str) -> Option<Profile> {
    all().into_iter().find(|p| p.id == id)
}

/// Klasör adı olarak karşılaştırma anahtarı. macOS/Windows dosya sistemleri büyük/küçük harf
/// duyarsızdır, Windows sondaki nokta ve boşlukları atar; bu yüzden "is", "Is" ve "is." aynı
/// klasöre düşer.
pub fn name_key(name: &str) -> String {
    name.trim_end_matches(['.', ' ']).to_lowercase()
}

/// Windows'ta klasör adı olamayan aygıt adları.
fn reserved_name(key: &str) -> bool {
    let stem = key.split('.').next().unwrap_or(key);
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || ((stem.starts_with("com") || stem.starts_with("lpt")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
}

/// Aynı araçta klasörü bu adla çakışan (harf / sondaki nokta farkı) başka bir profil.
pub fn folder_conflict<'a>(profiles: &'a [Profile], provider: &str, name: &str) -> Option<&'a Profile> {
    let k = name_key(name);
    profiles.iter().find(|p| p.provider == provider && p.name != name && name_key(&p.name) == k)
}

pub fn add(provider: &str, name: &str) -> Result<Profile> {
    add_in(&crate::data_dir(), provider, name)
}

pub fn add_in(base: &Path, provider: &str, name: &str) -> Result<Profile> {
    if !PROVIDERS.contains(&provider) {
        bail!("bilinmeyen araç: {provider}");
    }
    if provider == "antigravity" || provider.ends_with("_web") {
        bail!("bu araçta hesap geçişi uygulamanın / tarayıcının kendi içinden yapılır; ayrı profil desteklenmiyor");
    }
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        bail!("profil adı harf, rakam, - _ . içerebilir");
    }
    // Sonda nokta: Windows klasör adından atar, başka bir profille aynı klasöre düşebilir.
    if name.ends_with('.') || name.starts_with('.') {
        bail!("profil adı nokta ile başlayamaz ya da bitemez");
    }
    let key = name_key(name);
    if key == "default" {
        bail!("\"default\" adı varsayılan profile ayrılmış");
    }
    if reserved_name(&key) {
        bail!("bu ad Windows'ta klasör adı olamaz: {name}");
    }
    let mut v = load_custom_in(base);
    // Büyük/küçük harf ve sondaki nokta farkı aynı klasör demek (macOS/Windows).
    if let Some(p) = v.iter().find(|p| p.provider == provider && name_key(&p.name) == key) {
        bail!("bu profil zaten var ({}); ad yalnızca büyük/küçük harfle ayrılamaz", p.name);
    }
    let home = base.join("profiles").join(provider).join(name);
    std::fs::create_dir_all(&home)?;
    let p = Profile { id: format!("{provider}:{name}"), provider: provider.into(), name: name.into(), home: Some(home) };
    v.push(p.clone());
    save_custom_in(base, &v)?;
    Ok(p)
}

/// Profili listeden çıkarır. Dizin (giriş bilgileri dahil) silinmez; yolu döndürülür.
pub fn remove(id: &str) -> Result<Option<PathBuf>> {
    let base = crate::data_dir();
    let mut v = load_custom_in(&base);
    let home = v.iter().find(|p| p.id == id).and_then(|p| p.home.clone());
    v.retain(|p| p.id != id);
    save_custom_in(&base, &v)?;
    Ok(home)
}

fn notes_path() -> PathBuf {
    crate::data_dir().join("account-notes.json")
}

fn load_notes() -> std::collections::BTreeMap<String, String> {
    std::fs::read_to_string(notes_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Profile elle eklenen hesap notu (ör. otomatik okunamayan e-posta).
pub fn account_note(id: &str) -> Option<String> {
    load_notes().remove(id)
}

pub fn set_account_note(id: &str, note: &str) -> Result<()> {
    let mut m = load_notes();
    let note = note.trim();
    if note.is_empty() {
        m.remove(id);
    } else {
        m.insert(id.to_string(), note.chars().take(120).collect());
    }
    std::fs::create_dir_all(crate::data_dir())?;
    std::fs::write(notes_path(), serde_json::to_string_pretty(&m)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(tag: &str) -> PathBuf {
        let root = std::env::var_os("TAKIP_TEST_ROOT").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let d = root.join(format!("takip-profiles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn case_or_trailing_dot_variants_are_rejected() {
        let b = base("case");
        add_in(&b, "claude_code", "is").unwrap();
        // Büyük/küçük harf duyarsız dosya sisteminde aynı klasör.
        for dup in ["Is", "IS", "is.", "is ", "Is.."] {
            assert!(add_in(&b, "claude_code", dup).is_err(), "{dup} kabul edilmemeli");
        }
        // Başka araçta aynı ad ayrı klasör: serbest.
        add_in(&b, "codex", "Is").unwrap();
        for bad in ["Default", "DEFAULT", "con", "NUL.txt", "com1", ".gizli", "a."] {
            assert!(add_in(&b, "claude_code", bad).is_err(), "{bad}");
        }
        add_in(&b, "claude_code", "is2").unwrap();
        add_in(&b, "claude_code", "a.b").unwrap();
        let v = load_custom_in(&b);
        assert_eq!(v.iter().filter(|p| p.provider == "claude_code").count(), 3);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn detects_existing_folder_conflicts() {
        let mk = |n: &str| Profile { id: format!("claude_code:{n}"), provider: "claude_code".into(), name: n.into(), home: Some(PathBuf::from(n)) };
        let v = vec![mk("is"), mk("Is"), mk("x")];
        assert_eq!(folder_conflict(&v, "claude_code", "is").unwrap().name, "Is");
        assert_eq!(folder_conflict(&v, "claude_code", "Is").unwrap().name, "is");
        assert!(folder_conflict(&v, "claude_code", "x").is_none());
        assert!(folder_conflict(&v, "codex", "is").is_none());
        assert_eq!(name_key("Is. "), "is");
    }
}
