//! Aynı ağdaki telefon / tabletten erişim: widget arayüzünü ve sınırlı bir API'yi
//! `http://<bu-bilgisayarın-ip>:<port>` adresinde sunar.
//!
//! Güvenlik:
//! - Varsayılan kapalı; Ayar sekmesinden açılır.
//! - Her API isteği `X-Takip-Token` başlığında eşleştirme anahtarı taşır. Anahtar QR koddaki adresin
//!   `#k=` kısmındadır (adresin bu kısmı sunucuya / kayıtlara gitmez); telefon tarayıcısı saklar.
//! - Mobilden ayarlar, senkron bilgileri ve profil silme gibi işlemler yapılamaz (`dispatch` izin listesi).
//! - Bağlantı yerel ağda şifresiz HTTP'dir; güvenmediğiniz ağlarda açmayın.

use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::AppHandle;

static RUNNING: Mutex<Option<(u16, Arc<tiny_http::Server>)>> = Mutex::new(None);

#[derive(Serialize, Clone)]
pub struct LanInfo {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    pub error: Option<String>,
}

fn token_path() -> std::path::PathBuf {
    takip_core::data_dir().join("lan-token")
}

pub fn token() -> String {
    if let Ok(t) = std::fs::read_to_string(token_path()) {
        if t.trim().len() >= 32 {
            return t.trim().to_string();
        }
    }
    regenerate_token()
}

/// Yeni anahtar üretir; eski bağlantılar geçersiz olur.
pub fn regenerate_token() -> String {
    let t = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let p = token_path();
    let _ = std::fs::create_dir_all(takip_core::data_dir());
    let _ = std::fs::write(&p, &t);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    t
}

/// Yerel ağdaki IPv4 adresi (paket göndermeden, yönlendirme tablosundan).
pub fn local_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

pub fn info(error: Option<String>) -> LanInfo {
    let cfg = takip_core::settings::Settings::load().lan;
    let running = RUNNING.lock().unwrap().is_some();
    let url = local_ip().map(|ip| format!("http://{ip}:{}/#k={}", cfg.port, token()));
    let qr = url.as_ref().filter(|_| running).and_then(|u| {
        qrcode::QrCode::new(u.as_bytes())
            .ok()
            .map(|c| c.render::<qrcode::render::svg::Color>().min_dimensions(180, 180).quiet_zone(true).build())
    });
    LanInfo { enabled: cfg.enabled, running, port: cfg.port, url, qr_svg: qr, error }
}

fn stop() {
    if let Some((_, s)) = RUNNING.lock().unwrap().take() {
        s.unblock();
    }
}

/// Ayarlara göre sunucuyu başlatır / durdurur.
pub fn apply(app: &AppHandle) -> Result<(), String> {
    let cfg = takip_core::settings::Settings::load().lan;
    let cur = RUNNING.lock().unwrap().as_ref().map(|(p, _)| *p);
    if !cfg.enabled {
        stop();
        return Ok(());
    }
    if cur == Some(cfg.port) {
        return Ok(());
    }
    stop();
    let server = Arc::new(tiny_http::Server::http(("0.0.0.0", cfg.port)).map_err(|e| format!("{} portu açılamadı: {e}", cfg.port))?);
    *RUNNING.lock().unwrap() = Some((cfg.port, server.clone()));
    let app = app.clone();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let app = app.clone();
            // Uzun süren işlemler (sohbete mesaj) diğer istekleri bekletmesin.
            std::thread::spawn(move || handle(&app, req));
        }
    });
    Ok(())
}

fn header<'a>(req: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn eq_ct(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Arayüz dosyası: önce uygulamaya gömülü olanlar, geliştirmede `app/dist`.
fn asset(app: &AppHandle, path: &str) -> Option<(Vec<u8>, String)> {
    let path = if path.is_empty() || path == "/" { "index.html" } else { path.trim_start_matches('/') };
    if path.contains("..") {
        return None;
    }
    if let Some(a) = app.asset_resolver().get(path.to_string()) {
        return Some((a.bytes().to_vec(), a.mime_type().to_string()));
    }
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist").join(path);
    std::fs::read(&dist).ok().map(|b| (b, mime(path).to_string()))
}

fn respond(req: tiny_http::Request, code: u16, ctype: &str, body: Vec<u8>) {
    let r = tiny_http::Response::from_data(body)
        .with_status_code(code)
        .with_header(format!("Content-Type: {ctype}").parse::<tiny_http::Header>().unwrap())
        .with_header("Cache-Control: no-store".parse::<tiny_http::Header>().unwrap())
        .with_header("X-Content-Type-Options: nosniff".parse::<tiny_http::Header>().unwrap())
        .with_header("Referrer-Policy: no-referrer".parse::<tiny_http::Header>().unwrap());
    let _ = req.respond(r);
}

fn handle(app: &AppHandle, mut req: tiny_http::Request) {
    let url = req.url().split('?').next().unwrap_or("/").to_string();
    if let Some(cmd) = url.strip_prefix("/api/") {
        if req.method() != &tiny_http::Method::Post {
            return respond(req, 405, "application/json", b"{\"error\":\"POST\"}".to_vec());
        }
        let tok = token();
        if !header(&req, "X-Takip-Token").is_some_and(|t| eq_ct(t, &tok)) {
            return respond(req, 401, "application/json", r#"{"error":"eşleştirme anahtarı geçersiz; QR kodu yeniden okutun"}"#.as_bytes().to_vec());
        }
        let mut body = String::new();
        use std::io::Read;
        let _ = req.as_reader().take(1024 * 1024).read_to_string(&mut body);
        let args: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::json!({}));
        let cmd = cmd.to_string();
        return match crate::dispatch(app, &cmd, &args) {
            Ok(v) => respond(req, 200, "application/json", v.to_string().into_bytes()),
            Err(e) => respond(req, 400, "application/json", serde_json::json!({ "error": e }).to_string().into_bytes()),
        };
    }
    match asset(app, &url) {
        Some((b, m)) => respond(req, 200, &m, b),
        None => match asset(app, "index.html") {
            Some((b, m)) => respond(req, 200, &m, b),
            None => respond(req, 404, "text/plain; charset=utf-8", "Arayüz dosyaları bulunamadı (npm run build)".as_bytes().to_vec()),
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn qr_svg_is_generated() {
        let svg = qrcode::QrCode::new(b"http://192.168.1.5:47823/#k=0123456789abcdef0123456789abcdef")
            .unwrap()
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(180, 180)
            .build();
        assert!(svg.starts_with("<?xml") || svg.contains("<svg"));
        assert!(super::eq_ct("abc", "abc") && !super::eq_ct("abc", "abd") && !super::eq_ct("abc", "ab"));
    }
}
