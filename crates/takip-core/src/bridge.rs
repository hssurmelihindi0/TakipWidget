//! Tarayıcı eklentisi için yerel köprü: `http://127.0.0.1:47821`.
//!
//! Güvenlik:
//! - Yalnızca 127.0.0.1'e bağlanır (ağdan erişilemez).
//! - Her istek `X-Takip-Token` başlığında eşleştirme anahtarını taşımalı (`~/.takip/bridge-token`, 0600;
//!   widget'ın Ayar sekmesinde gösterilir, eklentinin ayarlarına bir kez yapıştırılır).
//! - `Origin` başlığı varsa yalnızca tarayıcı eklentisi kökenleri kabul edilir; web sayfaları istek atamaz.
//!
//! Uçlar:
//!   GET  /v1/ping                       → { ok, device }
//!   POST /v1/web-state   WebState       → site kotası + sekmeler
//!   GET  /v1/targets                    → devir hedefleri (bu cihaz + senkrondaki diğer cihazlar)
//!   POST /v1/handoff     HandoffRequest → web sohbetini yerel araca / başka cihaza devret

use crate::providers::web::{Web, WebChat, WebState, SITES};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;

pub const PORT: u16 = 47821;

/// Web sohbetine yazılmayı bekleyen mesaj.
#[derive(Debug, Clone, Serialize)]
pub struct OutMsg {
    pub id: String,
    pub site: String,
    pub session_id: String,
    pub text: String,
    #[serde(skip)]
    pub at: std::time::Instant,
}

static OUTBOX: std::sync::Mutex<Vec<OutMsg>> = std::sync::Mutex::new(Vec::new());

/// Mesajı eklentiye iletilmek üzere kuyruğa koyar. Sohbet sekmesi açık görünüyorsa `true`.
pub fn queue_web_message(site: &str, session_id: &str, text: &str) -> bool {
    let mut q = OUTBOX.lock().unwrap();
    q.retain(|m| m.at.elapsed() < std::time::Duration::from_secs(600));
    q.push(OutMsg { id: uuid::Uuid::new_v4().to_string(), site: site.into(), session_id: session_id.into(), text: text.into(), at: std::time::Instant::now() });
    SITES
        .iter()
        .find(|s| **s == site)
        .and_then(|s| Web::new(s).load())
        .is_some_and(|st| st.sessions.iter().any(|x| x.id == session_id && x.open))
}

fn take_outbox(site: &str, session_id: &str) -> Vec<OutMsg> {
    let mut q = OUTBOX.lock().unwrap();
    let (out, keep): (Vec<_>, Vec<_>) = q.drain(..).partition(|m| m.site == site && m.session_id == session_id);
    *q = keep;
    out.into_iter().filter(|m| m.at.elapsed() < std::time::Duration::from_secs(600)).collect()
}

#[derive(Debug, Deserialize)]
pub struct HandoffRequest {
    pub site: String,
    pub session_id: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub messages: Vec<crate::model::Message>,
    pub to_profile: String,
    /// Boşsa bu cihaz.
    pub to_device: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub enum BridgeEvent {
    /// Eklenti yeni durum gönderdi; widget yenileyebilir.
    StateUpdated(String),
    /// Web sohbeti devredildi.
    HandedOff { site: String, title: Option<String>, to: String },
}

pub fn token() -> Result<String> {
    let p = crate::data_dir().join("bridge-token");
    if let Ok(t) = std::fs::read_to_string(&p) {
        if t.trim().len() >= 32 {
            return Ok(t.trim().to_string());
        }
    }
    let t = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    std::fs::create_dir_all(crate::data_dir())?;
    std::fs::write(&p, &t)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(t)
}

fn origin_ok(origin: Option<&str>) -> bool {
    match origin {
        None => true, // eklentinin arka plan betiği / curl
        Some(o) => o.starts_with("chrome-extension://") || o.starts_with("moz-extension://") || o.starts_with("safari-web-extension://"),
    }
}

fn header<'a>(req: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn respond(req: tiny_http::Request, code: u16, body: Value) {
    let origin = header(&req, "Origin").filter(|o| origin_ok(Some(o))).map(String::from);
    let mut r = tiny_http::Response::from_string(body.to_string())
        .with_status_code(code)
        .with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap());
    if let Some(o) = origin {
        r = r
            .with_header(format!("Access-Control-Allow-Origin: {o}").parse::<tiny_http::Header>().unwrap())
            .with_header("Access-Control-Allow-Headers: Content-Type, X-Takip-Token".parse::<tiny_http::Header>().unwrap())
            .with_header("Access-Control-Allow-Methods: GET, POST, OPTIONS".parse::<tiny_http::Header>().unwrap());
    }
    let _ = req.respond(r);
}

fn targets() -> Value {
    let local: Vec<Value> = crate::sync::local_profiles()
        .into_iter()
        .filter(|p| p.available && !crate::handoff::is_web(p.id.split(':').next().unwrap_or("")))
        .map(|p| json!({ "device": null, "device_name": "Bu cihaz", "profile": p.id, "label": p.label }))
        .collect();
    let mut all = local;
    // Senkron açıksa diğer cihazlar.
    if let (Some(cfg), true) = (crate::settings::Settings::load().sync, crate::crypto::has_key()) {
        if let Ok(devs) = crate::sync::Client::new(&cfg).and_then(|c| c.pull()) {
            for d in devs.into_iter().filter(|d| !d.this_device && d.online) {
                for p in d.profiles.into_iter().filter(|p| p.available && !p.id.contains("_web")) {
                    all.push(json!({ "device": d.id, "device_name": d.name, "profile": p.id, "label": p.label }));
                }
            }
        }
    }
    Value::Array(all)
}

fn handle_handoff(r: HandoffRequest) -> Result<Value> {
    if !SITES.contains(&r.site.as_str()) {
        anyhow::bail!("bilinmeyen site");
    }
    if r.messages.is_empty() {
        anyhow::bail!("sohbette mesaj bulunamadı");
    }
    let web = Web::new(SITES.iter().find(|s| **s == r.site).unwrap());
    web.save_chat(&r.session_id, &WebChat { title: r.title.clone(), url: r.url.clone(), messages: r.messages })?;
    let from_profile = format!("{}:default", r.site);
    match r.to_device.filter(|d| !d.is_empty()) {
        None => {
            let res = crate::handoff::execute(&from_profile, &r.session_id, &r.to_profile, "web")?;
            Ok(json!({ "ok": true, "launched": res.launched, "package": res.package_path }))
        }
        Some(dev) => {
            let cfg = crate::settings::Settings::load().sync.ok_or_else(|| anyhow::anyhow!("senkron ayarlı değil"))?;
            let p = crate::handoff::prepare(&from_profile, &r.session_id, &r.to_profile)?;
            crate::sync::Client::new(&cfg)?.send_handoff(&p, &dev, &r.to_profile)?;
            Ok(json!({ "ok": true, "sent": true }))
        }
    }
}

/// Köprüyü arka planda başlatır. `on_event` widget'a haber vermek için.
pub fn start(on_event: impl Fn(BridgeEvent) + Send + 'static) -> Result<()> {
    let tok = token()?;
    let server = tiny_http::Server::http(("127.0.0.1", PORT)).map_err(|e| anyhow::anyhow!("köprü başlatılamadı ({PORT}): {e}"))?;
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let origin = header(&req, "Origin").map(String::from);
            if !origin_ok(origin.as_deref()) {
                respond(req, 403, json!({ "error": "köken reddedildi" }));
                continue;
            }
            if req.method() == &tiny_http::Method::Options {
                respond(req, 204, json!({}));
                continue;
            }
            if header(&req, "X-Takip-Token") != Some(tok.as_str()) {
                respond(req, 401, json!({ "error": "eşleştirme anahtarı geçersiz" }));
                continue;
            }
            let mut body = String::new();
            if req.as_reader().take(4 * 1024 * 1024).read_to_string(&mut body).is_err() {
                respond(req, 400, json!({ "error": "gövde okunamadı" }));
                continue;
            }
            let path = req.url().split('?').next().unwrap_or("").to_string();
            let result: Result<Value> = match (req.method().as_str(), path.as_str()) {
                ("GET", "/v1/ping") => Ok(json!({ "ok": true, "device": crate::device_name(), "version": env!("CARGO_PKG_VERSION") })),
                ("GET", "/v1/targets") => Ok(targets()),
                ("GET", "/v1/outbox") => {
                    let q: std::collections::HashMap<String, String> = req
                        .url()
                        .split_once('?')
                        .map(|(_, q)| q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect())
                        .unwrap_or_default();
                    Ok(json!(take_outbox(q.get("site").map(String::as_str).unwrap_or(""), q.get("session").map(String::as_str).unwrap_or(""))))
                }
                ("POST", "/v1/web-state") => serde_json::from_str::<WebState>(&body).map_err(Into::into).and_then(|st| {
                    let site = SITES.iter().find(|s| **s == st.site).ok_or_else(|| anyhow::anyhow!("bilinmeyen site"))?;
                    Web::new(site).save(st)?;
                    on_event(BridgeEvent::StateUpdated(site.to_string()));
                    Ok(json!({ "ok": true }))
                }),
                ("POST", "/v1/handoff") => serde_json::from_str::<HandoffRequest>(&body).map_err(Into::into).and_then(|r| {
                    let (site, title, to) = (r.site.clone(), r.title.clone(), r.to_profile.clone());
                    let v = handle_handoff(r)?;
                    on_event(BridgeEvent::HandedOff { site, title, to });
                    Ok(v)
                }),
                _ => Err(anyhow::anyhow!("bulunamadı")),
            };
            match result {
                Ok(v) => respond(req, 200, v),
                Err(e) => respond(req, 400, json!({ "error": e.to_string() })),
            }
        }
    });
    Ok(())
}
