//! Yeni bir terminal penceresinde, verilen dizin ve ortam değişkenleriyle komut başlatır.
//! Win / Mac / Linux. Komut geçici bir betik dosyasına yazılır, terminal o betiği çalıştırır.

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Komutu PATH'te ve yaygın kurulum dizinlerinde arar (GUI uygulamalarının PATH'i kısa olabilir).
pub fn find_in_path(bin: &str) -> Option<PathBuf> {
    if Path::new(bin).is_absolute() {
        return Path::new(bin).is_file().then(|| PathBuf::from(bin));
    }
    let home = dirs::home_dir().unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([
        home.join(".local/bin"),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        home.join(".claude/local"),
        home.join("AppData/Roaming/npm"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    dirs.iter().flat_map(|d| exts.iter().map(move |e| d.join(format!("{bin}{e}")))).find(|p| p.is_file())
}

/// Giriş kabuğunun PATH'i (GUI'den başlatılan uygulamada node, homebrew vb. bulunabilsin).
pub fn login_path() -> String {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let cur = std::env::var("PATH").unwrap_or_default();
        if cfg!(windows) {
            return cur;
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let out = Command::new(shell).args(["-lc", "printf %s \"$PATH\""]).stdin(std::process::Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() && !o.stdout.is_empty() => {
                let p = String::from_utf8_lossy(&o.stdout).to_string();
                if cur.is_empty() { p } else { format!("{p}:{cur}") }
            }
            _ => cur,
        }
    })
    .clone()
}

/// Komutu pencere açmadan çalıştırır, çıktısını döndürür. Süre aşılırsa süreç sonlandırılır.
pub fn run_captured(cwd: Option<&Path>, env: &[(String, String)], argv: &[String], timeout: std::time::Duration) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;
    let bin = find_in_path(&argv[0]).ok_or_else(|| anyhow::anyhow!("{} bulunamadı", argv[0]))?;
    let mut cmd = Command::new(bin);
    cmd.args(&argv[1..]).env("PATH", login_path()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    if let Some(d) = cwd.filter(|d| d.is_dir()) {
        cmd.current_dir(d);
    }
    let mut child = cmd.spawn()?;
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let t2 = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!("yanıt {} dakikada gelmedi; işlem durduruldu", timeout.as_secs() / 60);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let out = String::from_utf8_lossy(&t1.join().unwrap_or_default()).trim().to_string();
    let err = String::from_utf8_lossy(&t2.join().unwrap_or_default()).trim().to_string();
    if !status.success() {
        let tail: String = err.lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        bail!("komut hata verdi ({}): {}", status.code().unwrap_or(-1), if tail.is_empty() { out } else { tail });
    }
    // Çok uzun yanıtı kırp (sondan tut).
    let max = 20_000;
    Ok(if out.chars().count() > max { format!("…{}", out.chars().skip(out.chars().count() - max).collect::<String>()) } else { out })
}

/// URL'yi varsayılan tarayıcıda açar.
pub fn open_url(url: &str) -> Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        bail!("geçersiz adres");
    }
    if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()?;
    } else if cfg!(windows) {
        Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn()?;
    } else {
        Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn bat_quote(s: &str) -> String {
    // cmd.exe: % ikilenir, çift tırnak ikilenir.
    format!("\"{}\"", s.replace('%', "%%").replace('"', "\"\""))
}

fn script_dir() -> Result<PathBuf> {
    let d = crate::data_dir().join("launch");
    std::fs::create_dir_all(&d)?;
    // Bir günden eski betikleri temizle.
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() > 86_400);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(d)
}

/// `argv` komutunu yeni terminalde çalıştırır.
pub fn open_terminal(cwd: Option<&Path>, env: &[(String, String)], argv: &[String], title: &str) -> Result<PathBuf> {
    if argv.is_empty() {
        bail!("boş komut");
    }
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f");
    let dir = script_dir()?;

    if cfg!(windows) {
        let file = dir.join(format!("{stamp}.bat"));
        let mut s = format!("@echo off\r\ntitle {title}\r\n");
        if let Some(c) = cwd {
            s += &format!("cd /d {}\r\n", bat_quote(&c.to_string_lossy()));
        }
        for (k, v) in env {
            s += &format!("set \"{k}={}\"\r\n", v.replace('%', "%%"));
        }
        s += &argv.iter().map(|a| bat_quote(a)).collect::<Vec<_>>().join(" ");
        s += "\r\n";
        std::fs::write(&file, s)?;
        Command::new("cmd").args(["/C", "start", "", "cmd", "/K"]).arg(&file).spawn()?;
        return Ok(file);
    }

    let file = dir.join(format!("{stamp}.command"));
    let mut s = format!("#!/bin/sh\nprintf '\\033]0;%s\\007' {}\n", sh_quote(title));
    if let Some(c) = cwd {
        s += &format!("cd {} || exit 1\n", sh_quote(&c.to_string_lossy()));
    }
    for (k, v) in env {
        s += &format!("export {k}={}\n", sh_quote(v));
    }
    // Login shell'in PATH'ini al (Homebrew / npm global komutları bulunabilsin).
    s += "[ -n \"$SHELL\" ] && eval \"$($SHELL -lc 'echo export PATH=\\\"$PATH\\\"' 2>/dev/null)\"\n";
    s += &argv.iter().map(|a| sh_quote(a)).collect::<Vec<_>>().join(" ");
    s += "\nexec \"${SHELL:-/bin/sh}\" -l\n";
    std::fs::write(&file, s)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
    }

    if cfg!(target_os = "macos") {
        Command::new("open").arg(&file).spawn()?;
        return Ok(file);
    }

    // Linux: bilinen terminalleri sırayla dene.
    let f = file.to_string_lossy().to_string();
    let candidates: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("kitty", &[]),
        ("alacritty", &["-e"]),
        ("wezterm", &["start", "--"]),
        ("xfce4-terminal", &["-x"]),
        ("xterm", &["-e"]),
    ];
    for (bin, pre) in candidates {
        if Command::new(bin).args(*pre).arg(&f).spawn().is_ok() {
            return Ok(file);
        }
    }
    bail!("terminal bulunamadı; betik: {f}")
}
