use crate::model::{LimitWindow, Message, SessionInfo, TokenEvent};
use crate::profiles::Profile;
use anyhow::Result;
use chrono::{DateTime, Utc};
use std::path::Path;
use std::time::SystemTime;

pub mod antigravity;
pub mod claude_code;
pub mod codex;
pub mod gemini;
pub mod opencode;
pub mod web;

/// Her AI aracı için adaptör. Yeni araç eklemek = bu trait'i uygulayan yeni bir dosya.
pub trait Provider: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// Araç bu makinede kurulu / kullanılmış mı?
    fn detect(&self) -> bool;
    /// Güncel kota pencereleri (5 saat, haftalık...).
    fn usage(&self) -> Result<Vec<LimitWindow>>;
    /// `since` sonrasında etkinliği olan oturumlar.
    fn sessions(&self, since: DateTime<Utc>) -> Result<Vec<SessionInfo>>;
    /// `since` sonrasındaki token olayları (aylık analiz).
    fn token_events(&self, since: DateTime<Utc>) -> Result<Vec<TokenEvent>>;
    /// Oturumun sohbet metni (devir paketi için), eskiden yeniye.
    fn transcript(&self, session_id: &str) -> Result<Vec<Message>>;
    /// Oturum açmış hesap (e-posta, plan...). Giriş anahtarı dosyaları okunmaz.
    fn account(&self) -> Option<crate::model::AccountInfo> {
        None
    }
    /// Bu araçta, verilen ilk mesajla etkileşimli oturum açan komut.
    fn launch_argv(&self, prompt: Option<&str>) -> Vec<String>;

    /// Var olan sohbete etkileşimli devam eden komut (yeni terminalde açılır).
    fn resume_argv(&self, session_id: &str) -> Option<Vec<String>> {
        let bin = self.launch_argv(None).into_iter().next()?;
        let s = session_id.to_string();
        Some(match self.id() {
            "claude_code" => vec![bin, "--resume".into(), s],
            "codex" => vec![bin, "resume".into(), s],
            "gemini" => vec![bin, "--resume".into(), s],
            "opencode" => vec![bin, "--session".into(), s],
            "antigravity" => vec![bin, "--conversation".into(), s],
            _ => return None,
        })
    }

    /// Sohbete arka planda tek mesaj gönderip yanıtı yazdıran komut.
    /// `allow_edits` kapalıyken araç kendi güvenli varsayılanıyla (dosya değiştirmeden) çalışır.
    fn send_argv(&self, session_id: &str, msg: &str, allow_edits: bool) -> Option<Vec<String>> {
        let bin = self.launch_argv(None).into_iter().next()?;
        let s = session_id.to_string();
        // Tire ile başlayan mesaj bayrak sanılmasın.
        let m = if msg.starts_with('-') { format!(" {msg}") } else { msg.to_string() };
        let mut v: Vec<String> = match self.id() {
            "claude_code" => {
                let mut v = vec![bin, "-p".into(), "--resume".into(), s];
                if allow_edits {
                    v.extend(["--permission-mode".into(), "acceptEdits".into()]);
                }
                v
            }
            "codex" => {
                let mut v = vec![bin, "exec".into(), "resume".into(), "--skip-git-repo-check".into()];
                if allow_edits {
                    v.extend(["-c".into(), "sandbox_mode=\"workspace-write\"".into()]);
                }
                v.push(s);
                v
            }
            "gemini" => {
                let mut v = vec![bin, "--resume".into(), s];
                if allow_edits {
                    v.extend(["--approval-mode".into(), "auto_edit".into()]);
                }
                v.push("-p".into());
                v
            }
            "opencode" => vec![bin, "run".into(), "--session".into(), s],
            "antigravity" => {
                let mut v = vec![bin, "--conversation".into(), s];
                if allow_edits {
                    v.extend(["--mode".into(), "accept-edits".into()]);
                }
                v.push("-p".into());
                v
            }
            _ => return None,
        };
        v.push(m);
        Some(v)
    }
}

/// Bir profil için adaptör.
pub fn for_profile(p: &Profile) -> Option<Box<dyn Provider>> {
    let root = p.data_root();
    Some(match p.provider.as_str() {
        "claude_code" => Box::new(claude_code::ClaudeCode::new(root, p)),
        "codex" => Box::new(codex::Codex { home: root }),
        "gemini" => Box::new(gemini::Gemini { dir: root, daily_limit: crate::settings::Settings::load().gemini_daily_limit }),
        "opencode" => Box::new(opencode::OpenCode { dir: root }),
        "antigravity" => Box::new(antigravity::Antigravity { gemini_dir: root }),
        "claude_web" => Box::new(web::Web::new("claude_web")),
        "chatgpt_web" => Box::new(web::Web::new("chatgpt_web")),
        "gemini_web" => Box::new(web::Web::new("gemini_web")),
        _ => return None,
    })
}

/// Tüm profillerin adaptörleri.
pub fn all() -> Vec<(Profile, Box<dyn Provider>)> {
    crate::profiles::all().into_iter().filter_map(|p| for_profile(&p).map(|x| (p, x))).collect()
}

pub(crate) fn argv(bin: &str, flag: Option<&str>, prompt: Option<&str>) -> Vec<String> {
    let mut v = vec![bin.to_string()];
    if let Some(pr) = prompt {
        if let Some(f) = flag {
            v.push(f.into());
        }
        v.push(pr.into());
    }
    v
}

// ---- ortak yardımcılar ----

pub(crate) fn mtime(p: &Path) -> Option<DateTime<Utc>> {
    let t: SystemTime = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(t.into())
}

/// `root` altında, `since` sonrasında değişmiş `.jsonl` dosyaları (en yeni önce).
pub(crate) fn recent_jsonl(root: &Path, since: DateTime<Utc>) -> Vec<(std::path::PathBuf, DateTime<Utc>)> {
    let mut out: Vec<_> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let m = mtime(e.path())?;
            (m >= since).then(|| (e.into_path(), m))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

pub(crate) fn parse_ts(v: &serde_json::Value) -> Option<DateTime<Utc>> {
    match v {
        serde_json::Value::String(s) => DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)),
        serde_json::Value::Number(n) => {
            let x = n.as_f64()?;
            // saniye mi milisaniye mi?
            let secs = if x > 1e12 { x / 1000.0 } else { x };
            DateTime::from_timestamp(secs as i64, 0)
        }
        _ => None,
    }
}

pub(crate) fn u(v: &serde_json::Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(0)
}

/// Uzun mesajları devir paketi için kısaltır.
pub(crate) fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max).collect();
    format!("{head} …[kısaltıldı]")
}

pub(crate) fn pid_alive(pid: u32) -> bool {
    let mut sys = sysinfo::System::new();
    let p = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[p]), false);
    sys.process(p).is_some()
}
