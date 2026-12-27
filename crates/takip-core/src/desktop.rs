//! Masaüstü uygulamalarını (Claude Desktop, Codex Desktop) bir hesap profiliyle açma.
//!
//! Her profil için uygulamanın ayrı bir kullanıcı veri klasörü olur:
//! `TAKIP_HOME/apps/<uygulama>/<profil adı>`. "Buna geç" çalışan uygulamayı kibarca kapatır
//! (kapanmazsa durur) ve onu o klasörle yeniden açar. İlk açılışta kullanıcı o klasörde bir kez
//! giriş yapar. "default" profili uygulamayı bayraksız, kendi normal klasörüyle açar.
//!
//! Yöntemler kurulu uygulamaların app.asar'ı salt okunarak doğrulandı (2026-12):
//! - Claude (com.anthropic.claudefordesktop): userData'yı yalnızca CLAUDE_USER_DATA_DIR (imzalı
//!   sürümler yok sayıyor) ya da "custom-3p" kipinde değiştiriyor; `--user-data-dir` anahtarına
//!   kendisi de bakıyor. Chromium/Electron `--user-data-dir` → userData. ⇒ bayrak yeterli.
//! - Codex (com.openai.codex; macOS'ta "ChatGPT.app" adıyla da gelir): açılışta koşulsuz
//!   `app.setPath("userData", …)` çağırıyor, bu yüzden bayrak tek başına ezilir; ama yol
//!   `CODEX_ELECTRON_USER_DATA_PATH` ortam değişkeninden alınıyor ve hesap `CODEX_HOME`'dan okunuyor.
//!   Uygulamanın kendi "demo" başlatıcısı da `open -n --env CODEX_HOME=… --env
//!   CODEX_ELECTRON_USER_DATA_PATH=… <app> --args --user-data-dir=…` kullanıyor; aynısını yapıyoruz.
//! - OpenCode (ai.opencode.desktop): userData'yı koşulsuz eziyor; ortam değişkenini yalnızca
//!   paketlenmemiş / beta sürümde dinliyor ⇒ desteklenmiyor.
//!
//! Kimlik dosyalarına, çerezlere, keychain'e ve uygulamanın kendi klasörüne dokunulmaz.

use crate::profiles::Profile;
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// Yalnızca `--user-data-dir=<klasör>`.
    UserDataDir,
    /// Codex: `--user-data-dir` + CODEX_ELECTRON_USER_DATA_PATH + CODEX_HOME (profil dizini).
    CodexEnv,
    /// Ayrı hesapla açılamıyor.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

#[derive(Debug)]
pub struct DesktopApp {
    /// Klasör adında da kullanılır.
    pub id: &'static str,
    pub name: &'static str,
    /// Bu uygulamanın hesabını taşıyan profil türü.
    pub provider: &'static str,
    pub method: Method,
    /// Desteklenmiyorsa nedeni.
    pub note: &'static str,
    pub mac_bundle_id: &'static str,
    /// /Applications ve ~/Applications altında aranacak paket adları.
    pub mac_bundles: &'static [&'static str],
    /// %LOCALAPPDATA% altına göre yollar.
    pub win_paths: &'static [&'static str],
    pub win_image: &'static str,
    /// PATH'te aranacak komutlar.
    pub linux_bins: &'static [&'static str],
}

pub const APPS: &[DesktopApp] = &[
    DesktopApp {
        id: "claude",
        name: "Claude",
        provider: "claude_code",
        method: Method::UserDataDir,
        note: "",
        mac_bundle_id: "com.anthropic.claudefordesktop",
        mac_bundles: &["Claude.app"],
        win_paths: &["AnthropicClaude\\claude.exe"],
        win_image: "claude.exe",
        linux_bins: &["claude-desktop"],
    },
    DesktopApp {
        id: "codex",
        name: "Codex",
        provider: "codex",
        method: Method::CodexEnv,
        note: "",
        mac_bundle_id: "com.openai.codex",
        mac_bundles: &["Codex.app", "ChatGPT.app"],
        // Doğrulanmadı (Windows'ta Store paketi olabilir; o durumda bulunamaz).
        win_paths: &["Programs\\Codex\\Codex.exe"],
        win_image: "Codex.exe",
        linux_bins: &[],
    },
    DesktopApp {
        id: "opencode",
        name: "OpenCode",
        provider: "opencode",
        method: Method::Unsupported,
        note: "OpenCode masaüstü sürümü veri klasörünü değiştirmeye izin vermiyor; CLI profilini kullanın",
        mac_bundle_id: "ai.opencode.desktop",
        mac_bundles: &["OpenCode.app"],
        win_paths: &["Programs\\OpenCode\\OpenCode.exe"],
        win_image: "OpenCode.exe",
        linux_bins: &[],
    },
];

/// Profil türüne karşılık gelen masaüstü uygulaması.
pub fn app_for_provider(provider: &str) -> Option<&'static DesktopApp> {
    APPS.iter().find(|a| a.provider == provider)
}

pub fn app_by_id(id: &str) -> Option<&'static DesktopApp> {
    APPS.iter().find(|a| a.id == id)
}

/// Profilin uygulama klasörü: `<base>/apps/<uygulama>/<profil adı>`. Varsayılan profilde `None`
/// (uygulamanın kendi klasörü kullanılır, ona dokunulmaz).
pub fn app_data_dir_in(base: &Path, app: &DesktopApp, prof: &Profile) -> Result<Option<PathBuf>> {
    if prof.is_default() {
        return Ok(None);
    }
    if prof.provider != app.provider {
        bail!("{} profili {} uygulamasıyla açılamaz", prof.id, app.name);
    }
    let n = &prof.name;
    if n.is_empty() || n == "." || n == ".." || !n.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        bail!("geçersiz profil adı: {n}");
    }
    Ok(Some(base.join("apps").join(app.id).join(n)))
}

pub fn app_data_dir(app: &DesktopApp, prof: &Profile) -> Result<Option<PathBuf>> {
    app_data_dir_in(&crate::data_dir(), app, prof)
}

/// Başlatma planı (saf; çalıştırılmaz).
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Alt süreçten kaldırılacak değişkenler (varsayılan profil, widget'ın ortamından sızmasın).
    pub env_remove: Vec<String>,
}

const CODEX_VARS: &[&str] = &["CODEX_ELECTRON_USER_DATA_PATH", "CODEX_HOME"];

pub fn plan(os: Os, app: &DesktopApp, prof: &Profile, app_path: &Path, data_dir: Option<&Path>) -> Result<LaunchPlan> {
    if app.method == Method::Unsupported {
        bail!("{}: {}", app.name, app.note);
    }
    let mut env: Vec<(String, String)> = vec![];
    let mut flags: Vec<String> = vec![];
    let mut env_remove: Vec<String> = vec![];
    match data_dir {
        Some(d) => {
            let d = d.to_string_lossy().to_string();
            flags.push(format!("--user-data-dir={d}"));
            if app.method == Method::CodexEnv {
                let home = prof.home.as_ref().ok_or_else(|| anyhow!("profil dizini yok"))?;
                env.push(("CODEX_HOME".into(), home.to_string_lossy().to_string()));
                env.push(("CODEX_ELECTRON_USER_DATA_PATH".into(), d));
            }
        }
        None => {
            if app.method == Method::CodexEnv {
                env_remove = CODEX_VARS.iter().map(|s| s.to_string()).collect();
            }
        }
    }
    let app_s = app_path.to_string_lossy().to_string();
    Ok(match os {
        Os::Mac => {
            // `open` ortamı uygulamaya geçirmez; değişkenler --env ile verilir.
            let mut args: Vec<String> = vec![];
            if data_dir.is_some() {
                args.push("-n".into());
            }
            for (k, v) in &env {
                args.push("--env".into());
                args.push(format!("{k}={v}"));
            }
            args.push("-a".into());
            args.push(app_s);
            if !flags.is_empty() {
                args.push("--args".into());
                args.extend(flags);
            }
            LaunchPlan { program: "open".into(), args, env: vec![], env_remove }
        }
        _ => LaunchPlan { program: app_path.to_path_buf(), args: flags, env, env_remove },
    })
}

/// Süreç yönetimi; testlerde sahtesi verilir.
pub trait Sys {
    fn is_running(&self, app: &DesktopApp) -> bool;
    /// Kibarca kapatma isteği (zorla öldürme yok). Hata dönse de kapanış `is_running` ile beklenir
    /// (ör. Windows'ta penceresiz Electron yardımcıları taskkill'e hata kodu döndürür).
    fn request_quit(&self, app: &DesktopApp) -> Result<()>;
    fn spawn(&self, plan: &LaunchPlan) -> Result<()>;
    fn sleep(&self, d: Duration);
}

#[derive(Debug, Clone, Serialize)]
pub struct SwitchResult {
    pub app: String,
    pub profile_id: String,
    pub data_dir: Option<PathBuf>,
    /// Klasör yeni oluşturuldu: kullanıcı bu hesapla bir kez giriş yapmalı.
    pub first_login: bool,
    pub message: String,
}

/// Kapanmasını bekleme: her istekten sonra en fazla bu kadar yoklanır.
const QUIT_POLLS: u32 = 20;
const QUIT_POLL: Duration = Duration::from_millis(250);
const QUIT_TRIES: u32 = 2;

/// Aynı anda tek geçiş: ikinci istek beklemeden hata döner.
static SWITCHING: AtomicBool = AtomicBool::new(false);

struct Busy<'a>(&'a AtomicBool);
impl<'a> Busy<'a> {
    fn take(flag: &'a AtomicBool) -> Result<Self> {
        if flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            bail!("Bir masaüstü geçişi zaten sürüyor; bitmesini bekleyin.");
        }
        Ok(Busy(flag))
    }
}
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub fn switch_with(sys: &dyn Sys, os: Os, base: &Path, app: &DesktopApp, prof: &Profile, app_path: &Path, busy: &AtomicBool) -> Result<SwitchResult> {
    let _busy = Busy::take(busy)?;
    // Önce her şeyi doğrula; desteklenmeyen / hatalı durumda uygulamayı kapatma.
    let dir = app_data_dir_in(base, app, prof)?;
    let plan = plan(os, app, prof, app_path, dir.as_deref())?;

    if sys.is_running(app) {
        let mut closed = false;
        let mut quit_err: Option<anyhow::Error> = None;
        'outer: for _ in 0..QUIT_TRIES {
            if let Err(e) = sys.request_quit(app) {
                quit_err = Some(e);
            }
            for _ in 0..QUIT_POLLS {
                sys.sleep(QUIT_POLL);
                if !sys.is_running(app) {
                    closed = true;
                    break 'outer;
                }
            }
        }
        if !closed {
            if let Some(e) = quit_err {
                bail!("{} kapanmadı: {e}", app.name);
            }
            bail!("{} kapanmadı (kaydedilmemiş bir iş ya da açık bir pencere olabilir). Uygulamayı elle kapatıp yeniden deneyin.", app.name);
        }
    }

    let first_login = match &dir {
        Some(d) => {
            let fresh = !d.exists();
            std::fs::create_dir_all(d)?;
            fresh
        }
        None => false,
    };
    sys.spawn(&plan)?;
    let message = if first_login {
        format!("{} bu hesabın klasörüyle açıldı. İlk kez: bu hesapla bir kez giriş yapın; sonraki geçişlerde oturum hazır olur.", app.name)
    } else if dir.is_some() {
        format!("{} {} hesabıyla açıldı.", app.name, prof.label())
    } else {
        format!("{} varsayılan hesabıyla açıldı.", app.name)
    };
    Ok(SwitchResult { app: app.id.into(), profile_id: prof.id.clone(), data_dir: dir, first_login, message })
}

// ---- gerçek sistem ----

fn mac_bundle_matches(bundle: &Path, id: &str) -> bool {
    std::fs::read_to_string(bundle.join("Contents/Info.plist"))
        .map(|s| plist_bundle_id(&s).as_deref() == Some(id))
        .unwrap_or(false)
}

/// XML Info.plist'ten CFBundleIdentifier.
fn plist_bundle_id(xml: &str) -> Option<String> {
    let rest = &xml[xml.find("<key>CFBundleIdentifier</key>")? + 30..];
    let s = rest.find("<string>")? + 8;
    let e = rest[s..].find("</string>")? + s;
    Some(rest[s..e].trim().to_string())
}

/// Uygulamanın kurulu olduğu yol.
pub fn detect(app: &DesktopApp) -> Option<PathBuf> {
    match Os::current() {
        Os::Mac => {
            let home = dirs::home_dir().unwrap_or_default();
            [PathBuf::from("/Applications"), home.join("Applications")]
                .iter()
                .flat_map(|d| app.mac_bundles.iter().map(move |b| d.join(b)))
                .find(|p| mac_bundle_matches(p, app.mac_bundle_id))
        }
        Os::Windows => {
            let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
            app.win_paths.iter().map(|p| base.join(p)).find(|p| p.is_file())
        }
        Os::Linux => app.linux_bins.iter().find_map(|b| crate::launch::find_in_path(b)),
    }
}

/// Gerçek süreç yönetimi. `app_path` kurulu uygulamanın yolu (Windows'ta süreçler bu klasöre
/// göre ayırt edilir; aynı adlı CLI süreçleri, ör. `claude.exe`, kapatılmaz).
pub struct RealSys {
    pub app_path: PathBuf,
}

impl RealSys {
    fn linux_name(app: &DesktopApp) -> &'static str {
        app.linux_bins.first().copied().unwrap_or(app.id)
    }

    /// Windows: uygulamanın kurulum klasöründen çalışan süreçlerin PID'leri.
    fn win_pids(&self) -> Vec<u32> {
        let Some(dir) = win_install_dir(&self.app_path) else { return vec![] };
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", WIN_PS_PROCS])
            .stdin(std::process::Stdio::null())
            .output();
        match out {
            Ok(o) => win_pids_under(&String::from_utf8_lossy(&o.stdout), &dir),
            Err(_) => vec![],
        }
    }
}

/// Her satır `<pid>\t<exe yolu>`.
const WIN_PS_PROCS: &str = "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId)`t$($_.ExecutablePath)\" }";

/// Windows kurulum klasörü: exe'nin bulunduğu klasör (Squirrel'de `app-x.y\…exe` alt klasörleri de kapsanır).
fn win_install_dir(exe: &Path) -> Option<String> {
    // Saf dize işlemi: Windows yolu başka platformdaki testte de aynı ayrışsın.
    let p = exe.to_string_lossy().replace('/', "\\");
    let (d, _) = p.rsplit_once('\\')?;
    let d = d.trim_end_matches('\\');
    (!d.is_empty()).then(|| format!("{d}\\"))
}

/// `<pid>\t<yol>` satırlarından yolu `dir` (sonu `\`) altında olanların PID'leri; harf duyarsız.
fn win_pids_under(out: &str, dir: &str) -> Vec<u32> {
    let dir = dir.to_lowercase();
    out.lines()
        .filter_map(|l| {
            let (pid, path) = l.trim_end_matches('\r').split_once('\t')?;
            let path = path.trim().replace('/', "\\").to_lowercase();
            path.starts_with(&dir).then(|| pid.trim().parse().ok()).flatten()
        })
        .collect()
}

/// `taskkill /PID a /PID b` (zorlamasız).
fn win_taskkill_args(pids: &[u32]) -> Vec<String> {
    pids.iter().flat_map(|p| ["/PID".to_string(), p.to_string()]).collect()
}

/// Erken çıkışı yakalamak için beklenecek süre.
const EARLY_EXIT: Duration = Duration::from_millis(1000);

/// Süreci başlatır. `wait` ise bitmesini bekler ve çıkış kodunu denetler (macOS `open` hemen
/// döner). Değilse `early` boyunca erken hata çıkışını yoklar, sonra çocuğu arka plan iş
/// parçacığında `wait` eder (zombi kalmaz; `pgrep` kapanmış uygulamayı çalışıyor sanmaz).
/// Çocuğun PID'ini döndürür.
pub fn run_detached(mut c: Command, wait: bool, early: Duration) -> Result<u32> {
    let mut child = c.spawn()?;
    let pid = child.id();
    if wait {
        let st = child.wait()?;
        if !st.success() {
            bail!("uygulama başlatılamadı (çıkış kodu {:?})", st.code());
        }
        return Ok(pid);
    }
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait()? {
            if !st.success() {
                bail!("uygulama hemen kapandı (çıkış kodu {:?})", st.code());
            }
            return Ok(pid);
        }
        if start.elapsed() >= early {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

impl Sys for RealSys {
    fn is_running(&self, app: &DesktopApp) -> bool {
        let out = match Os::current() {
            Os::Mac => Command::new("osascript")
                .args(["-e", &format!("application id \"{}\" is running", app.mac_bundle_id)])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true"),
            Os::Windows => Ok(!self.win_pids().is_empty()),
            Os::Linux => Command::new("pgrep").args(["-x", Self::linux_name(app)]).output().map(|o| o.status.success()),
        };
        out.unwrap_or(false)
    }

    fn request_quit(&self, app: &DesktopApp) -> Result<()> {
        let st = match Os::current() {
            Os::Mac => Command::new("osascript").args(["-e", &format!("quit app id \"{}\"", app.mac_bundle_id)]).status()?,
            // /F yok: pencereye kapatma mesajı gönderir. Ada göre değil PID'e göre (CLI kapanmasın).
            Os::Windows => {
                let pids = self.win_pids();
                if pids.is_empty() {
                    return Ok(());
                }
                Command::new("taskkill").args(win_taskkill_args(&pids)).status()?
            }
            // SIGTERM: Electron normal kapanış yapar.
            Os::Linux => Command::new("pkill").args(["-TERM", "-x", Self::linux_name(app)]).status()?,
        };
        if !st.success() {
            bail!("{} kapatma isteği gönderilemedi (izin verilmemiş olabilir)", app.name);
        }
        Ok(())
    }

    fn spawn(&self, p: &LaunchPlan) -> Result<()> {
        let mut c = Command::new(&p.program);
        c.args(&p.args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        for k in &p.env_remove {
            c.env_remove(k);
        }
        for (k, v) in &p.env {
            c.env(k, v);
        }
        // macOS: `open` uygulamayı başlatıp hemen döner; çıkış kodu açılıp açılmadığını söyler.
        run_detached(c, Os::current() == Os::Mac, EARLY_EXIT)?;
        Ok(())
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub installed: bool,
    pub supported: bool,
    pub note: String,
    /// Bu uygulama için klasörü oluşmuş (en az bir kez açılmış) profiller.
    pub opened_profiles: Vec<String>,
}

/// Bilinen uygulamalar ve kurulu olup olmadıkları.
pub fn list() -> Vec<AppInfo> {
    APPS.iter()
        .map(|a| {
            let opened = crate::profiles::all()
                .into_iter()
                .filter(|p| p.provider == a.provider)
                .filter(|p| app_data_dir(a, p).ok().flatten().is_some_and(|d| d.exists()))
                .map(|p| p.id)
                .collect();
            AppInfo {
                id: a.id.into(),
                name: a.name.into(),
                provider: a.provider.into(),
                installed: detect(a).is_some(),
                supported: a.method != Method::Unsupported,
                note: a.note.into(),
                opened_profiles: opened,
            }
        })
        .collect()
}

/// Profilin masaüstü uygulamasını o hesapla açar.
pub fn switch_to(profile_id: &str) -> Result<SwitchResult> {
    let prof = crate::profiles::get(profile_id).ok_or_else(|| anyhow!("profil yok: {profile_id}"))?;
    let app = app_for_provider(&prof.provider).ok_or_else(|| anyhow!("bu araç için masaüstü uygulaması yok"))?;
    if app.method == Method::Unsupported {
        bail!("{}: {}", app.name, app.note);
    }
    if let Some(o) = crate::profiles::folder_conflict(&crate::profiles::all(), &prof.provider, &prof.name) {
        bail!("{} ve {} profilleri aynı klasörü paylaşıyor (büyük/küçük harf farkı); birini kaldırın", prof.name, o.name);
    }
    let path = detect(app).ok_or_else(|| anyhow!("{} masaüstü uygulaması bulunamadı", app.name))?;
    switch_with(&RealSys { app_path: path.clone() }, Os::current(), &crate::data_dir(), app, &prof, &path, &SWITCHING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc, Mutex};

    struct Fake {
        running: Mutex<bool>,
        /// Kapatma isteğine uyuyor mu?
        obeys: bool,
        /// request_quit hata dönsün mü (ör. taskkill penceresiz yardımcılar için hata verir).
        quit_err: bool,
        log: Mutex<Vec<String>>,
        spawned: Mutex<Vec<LaunchPlan>>,
        /// İlk is_running çağrısında: `entered`a haber ver, `hold`dan izin bekle.
        gate: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    }
    impl Fake {
        fn new(running: bool, obeys: bool) -> Self {
            Self { running: Mutex::new(running), obeys, quit_err: false, log: Mutex::new(vec![]), spawned: Mutex::new(vec![]), gate: Mutex::new(None) }
        }
        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }
    impl Sys for Fake {
        fn is_running(&self, _: &DesktopApp) -> bool {
            if let Some((entered, hold)) = self.gate.lock().unwrap().take() {
                entered.send(()).unwrap();
                hold.recv().unwrap();
            }
            *self.running.lock().unwrap()
        }
        fn request_quit(&self, _: &DesktopApp) -> Result<()> {
            self.log.lock().unwrap().push("quit".into());
            if self.obeys {
                *self.running.lock().unwrap() = false;
            }
            if self.quit_err {
                bail!("taskkill: çıkış kodu 128");
            }
            Ok(())
        }
        fn spawn(&self, p: &LaunchPlan) -> Result<()> {
            self.log.lock().unwrap().push("spawn".into());
            self.spawned.lock().unwrap().push(p.clone());
            Ok(())
        }
        fn sleep(&self, _: Duration) {}
    }

    fn base(tag: &str) -> PathBuf {
        let root = std::env::var_os("TAKIP_TEST_ROOT").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let d = root.join(format!("takip-desktop-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn prof(provider: &str, name: &str, base: &Path) -> Profile {
        Profile { id: format!("{provider}:{name}"), provider: provider.into(), name: name.into(), home: Some(base.join("profiles").join(provider).join(name)) }
    }

    fn claude() -> &'static DesktopApp {
        app_by_id("claude").unwrap()
    }
    fn codex() -> &'static DesktopApp {
        app_by_id("codex").unwrap()
    }

    #[test]
    fn profile_to_app_mapping() {
        assert_eq!(app_for_provider("claude_code").unwrap().id, "claude");
        assert_eq!(app_for_provider("codex").unwrap().id, "codex");
        assert_eq!(app_for_provider("opencode").unwrap().method, Method::Unsupported);
        assert!(app_for_provider("gemini").is_none());
        assert!(app_for_provider("claude_web").is_none());
    }

    #[test]
    fn data_dir_path_and_validation() {
        let b = PathBuf::from("/x/takip");
        let p = prof("claude_code", "is", &b);
        assert_eq!(app_data_dir_in(&b, claude(), &p).unwrap(), Some(b.join("apps/claude/is")));
        assert_eq!(app_data_dir_in(&b, claude(), &Profile::default_for("claude_code")).unwrap(), None);
        // Başka aracın profili, kaçış denemeleri reddedilir.
        assert!(app_data_dir_in(&b, claude(), &prof("codex", "is", &b)).is_err());
        for bad in ["..", "../x", "a/b", "a\\b", ""] {
            assert!(app_data_dir_in(&b, claude(), &prof("claude_code", bad, &b)).is_err(), "{bad}");
        }
    }

    #[test]
    fn default_profile_launches_without_flag_or_env() {
        let b = PathBuf::from("/x/takip");
        let app = Path::new("/Applications/Claude.app");
        let d = Profile::default_for("claude_code");
        for os in [Os::Mac, Os::Windows, Os::Linux] {
            let p = plan(os, claude(), &d, app, None).unwrap();
            assert!(p.args.iter().all(|a| !a.contains("user-data-dir") && a != "-n" && a != "--env"), "{os:?} {:?}", p.args);
            assert!(p.env.is_empty());
        }
        let p = plan(Os::Mac, claude(), &d, app, app_data_dir_in(&b, claude(), &d).unwrap().as_deref()).unwrap();
        assert_eq!(p.args, vec!["-a", "/Applications/Claude.app"]);
        // Codex varsayılanı: widget'ın ortamındaki CODEX_HOME sızmasın.
        let p = plan(Os::Linux, codex(), &Profile::default_for("codex"), Path::new("/bin/codex"), None).unwrap();
        assert!(p.env.is_empty() && p.env_remove.contains(&"CODEX_HOME".to_string()));
    }

    #[test]
    fn argv_for_custom_profiles() {
        let b = PathBuf::from("/x/takip");
        let p = prof("claude_code", "is", &b);
        let dir = b.join("apps/claude/is");
        let mac = plan(Os::Mac, claude(), &p, Path::new("/Applications/Claude.app"), Some(&dir)).unwrap();
        assert_eq!(mac.program, PathBuf::from("open"));
        assert_eq!(mac.args, vec!["-n", "-a", "/Applications/Claude.app", "--args", "--user-data-dir=/x/takip/apps/claude/is"]);
        let lin = plan(Os::Linux, claude(), &p, Path::new("/usr/bin/claude-desktop"), Some(&dir)).unwrap();
        assert_eq!(lin.program, PathBuf::from("/usr/bin/claude-desktop"));
        assert_eq!(lin.args, vec!["--user-data-dir=/x/takip/apps/claude/is"]);

        let c = prof("codex", "is", &b);
        let cdir = b.join("apps/codex/is");
        let mac = plan(Os::Mac, codex(), &c, Path::new("/Applications/ChatGPT.app"), Some(&cdir)).unwrap();
        assert_eq!(
            mac.args,
            vec![
                "-n",
                "--env",
                "CODEX_HOME=/x/takip/profiles/codex/is",
                "--env",
                "CODEX_ELECTRON_USER_DATA_PATH=/x/takip/apps/codex/is",
                "-a",
                "/Applications/ChatGPT.app",
                "--args",
                "--user-data-dir=/x/takip/apps/codex/is"
            ]
        );
        let win = plan(Os::Windows, codex(), &c, Path::new("C:/Codex.exe"), Some(&cdir)).unwrap();
        assert!(win.env.contains(&("CODEX_ELECTRON_USER_DATA_PATH".into(), "/x/takip/apps/codex/is".into())));
    }

    #[test]
    fn switch_quits_then_launches_and_creates_only_takip_dir() {
        let b = base("ok");
        let p = prof("claude_code", "is", &b);
        let f = Fake::new(true, true);
        let r = switch_with(&f, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &AtomicBool::new(false)).unwrap();
        assert_eq!(f.log(), vec!["quit", "spawn"]);
        assert!(r.first_login);
        let d = r.data_dir.unwrap();
        assert!(d.starts_with(&b) && d.is_dir());
        // Plan bu klasörü gösteriyor.
        assert!(f.spawned.lock().unwrap()[0].args.contains(&format!("--user-data-dir={}", d.display())));
        // İkinci geçiş: giriş notu yok.
        let f2 = Fake::new(false, true);
        let r2 = switch_with(&f2, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &AtomicBool::new(false)).unwrap();
        assert!(!r2.first_login);
        assert_eq!(f2.log(), vec!["spawn"]);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn default_switch_creates_nothing() {
        let b = base("def");
        let f = Fake::new(false, true);
        let r = switch_with(&f, Os::Mac, &b, claude(), &Profile::default_for("claude_code"), Path::new("/Applications/Claude.app"), &AtomicBool::new(false)).unwrap();
        assert!(r.data_dir.is_none() && !r.first_login);
        assert!(!b.exists(), "varsayılan profil klasör oluşturmamalı");
        assert!(f.spawned.lock().unwrap()[0].args.iter().all(|a| !a.contains("user-data-dir")));
    }

    #[test]
    fn stops_if_app_does_not_quit() {
        let b = base("stuck");
        let p = prof("claude_code", "is", &b);
        let f = Fake::new(true, false);
        let e = switch_with(&f, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &AtomicBool::new(false)).unwrap_err();
        assert!(e.to_string().contains("kapanmadı"));
        assert!(f.spawned.lock().unwrap().is_empty(), "kapanmayan uygulamanın yanına yenisi açılmamalı");
        assert!(!b.exists());
    }

    #[test]
    fn unsupported_or_invalid_never_quits() {
        let b = base("unsup");
        let f = Fake::new(true, true);
        let oc = app_by_id("opencode").unwrap();
        assert!(switch_with(&f, Os::Mac, &b, oc, &prof("opencode", "is", &b), Path::new("/Applications/OpenCode.app"), &AtomicBool::new(false)).is_err());
        assert!(switch_with(&f, Os::Mac, &b, claude(), &prof("claude_code", "../x", &b), Path::new("/A"), &AtomicBool::new(false)).is_err());
        assert!(f.log().is_empty(), "doğrulama başarısızken uygulama kapatılmamalı");
    }

    #[test]
    fn reads_bundle_id_from_plist() {
        let x = "<dict>\n\t<key>CFBundleExecutable</key>\n\t<string>ChatGPT</string>\n\t<key>CFBundleIdentifier</key>\n\t<string>com.openai.codex</string>\n</dict>";
        assert_eq!(plist_bundle_id(x).as_deref(), Some("com.openai.codex"));
        assert_eq!(plist_bundle_id("<dict></dict>"), None);
    }

    #[test]
    fn quit_request_error_still_waits_and_launches() {
        let b = base("quiterr");
        let p = prof("claude_code", "is", &b);
        // Kapatma isteği hata koduyla döndü ama uygulama kapandı: geçiş sürmeli.
        let mut f = Fake::new(true, true);
        f.quit_err = true;
        let r = switch_with(&f, Os::Windows, &b, claude(), &p, Path::new("C:/A/claude.exe"), &AtomicBool::new(false));
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(f.log(), vec!["quit", "spawn"]);
        // Hata verdi ve kapanmadı: hata bildirilir, açılış yapılmaz.
        let mut f = Fake::new(true, false);
        f.quit_err = true;
        let e = switch_with(&f, Os::Windows, &b, claude(), &p, Path::new("C:/A/claude.exe"), &AtomicBool::new(false)).unwrap_err();
        assert!(e.to_string().contains("kapanmadı") && e.to_string().contains("128"), "{e}");
        assert!(f.spawned.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn concurrent_switch_is_rejected() {
        let b = base("busy");
        let p = prof("claude_code", "is", &b);
        let lock = Arc::new(AtomicBool::new(false));
        let first = Arc::new(Fake::new(false, true));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (hold_tx, hold_rx) = mpsc::channel();
        *first.gate.lock().unwrap() = Some((entered_tx, hold_rx));
        let t = {
            let (first, lock, b, p) = (first.clone(), lock.clone(), b.clone(), p.clone());
            std::thread::spawn(move || switch_with(&*first, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &lock))
        };
        entered_rx.recv().unwrap();
        // İlk geçiş sürerken ikincisi hemen hata döner ve hiçbir şeye dokunmaz.
        let second = Fake::new(true, true);
        let e = switch_with(&second, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &lock).unwrap_err();
        assert!(e.to_string().contains("sürüyor"), "{e}");
        assert!(second.log().is_empty());
        hold_tx.send(()).unwrap();
        t.join().unwrap().unwrap();
        assert_eq!(first.log(), vec!["spawn"]);
        // Bitince (hata sonrası da) kilit bırakılır.
        let third = Fake::new(false, true);
        switch_with(&third, Os::Mac, &b, claude(), &p, Path::new("/Applications/Claude.app"), &lock).unwrap();
        assert!(switch_with(&third, Os::Mac, &b, claude(), &prof("claude_code", "..", &b), Path::new("/A"), &lock).is_err());
        assert!(!lock.load(Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn windows_matches_by_install_dir_not_image_name() {
        let exe = Path::new(r"C:\Users\u\AppData\Local\AnthropicClaude\claude.exe");
        let dir = win_install_dir(exe).unwrap();
        assert_eq!(dir, r"C:\Users\u\AppData\Local\AnthropicClaude\");
        let out = "4\t\r\n\
                   100\tC:\\Users\\u\\AppData\\Local\\AnthropicClaude\\claude.exe\r\n\
                   101\tc:\\users\\u\\appdata\\local\\anthropicclaude\\app-1.2.3\\claude.exe\r\n\
                   200\tC:\\Users\\u\\.local\\bin\\claude.exe\r\n\
                   201\tC:\\Users\\u\\AppData\\Local\\AnthropicClaudeCli\\claude.exe\r\n\
                   202\tC:\\Program Files\\nodejs\\node.exe\r\n";
        // CLI'nin claude.exe'si (200) ve benzer adlı klasör (201) eşleşmez.
        assert_eq!(win_pids_under(out, &dir), vec![100, 101]);
        assert_eq!(win_taskkill_args(&[100, 101]), vec!["/PID", "100", "/PID", "101"]);
        assert!(win_taskkill_args(&[100]).iter().all(|a| a != "/F" && a != "/IM"));
    }

    #[cfg(unix)]
    fn proc_state(pid: u32) -> String {
        let o = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn launcher_exit_code_is_checked() {
        // `open` gibi beklenen başlatıcı hata verirse bildirilir.
        assert!(run_detached(Command::new("false"), true, EARLY_EXIT).is_err());
        assert!(run_detached(Command::new("true"), true, EARLY_EXIT).is_ok());
        // Beklenmeyen süreç hemen hata koduyla çıkarsa bildirilir.
        assert!(run_detached(Command::new("false"), false, Duration::from_millis(800)).is_err());
        // Uzun süren süreç: erken-çıkış süresi dolunca başarı.
        let mut c = Command::new("sleep");
        c.arg("0.5");
        let t = Instant::now();
        let pid = run_detached(c, false, Duration::from_millis(200)).unwrap();
        assert!(t.elapsed() < Duration::from_millis(450));
        // Çıktıktan sonra zombi kalmaz (arka planda wait edilir).
        std::thread::sleep(Duration::from_millis(1200));
        let st = proc_state(pid);
        assert!(!st.starts_with('Z'), "zombi kaldı: {st}");
    }
}
