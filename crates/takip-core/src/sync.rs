//! Cihazlar arası senkron: Supabase ya da doğrudan Postgres / SQL Server / MongoDB (kendi sunucunuz).
//!
//! - Giriş: e-posta ile tek kullanımlık kod (GoTrue `/auth/v1/otp` + `/auth/v1/verify`).
//!   Oturum `~/.takip/sync-session.json` dosyasında (yalnızca kullanıcı okuyabilir) tutulur.
//! - Gönder: bu cihazın son durumu (`devices`, `usage_snapshots`, `sessions`) PostgREST upsert ile yazılır,
//!   bu turda yazılmayan eski satırlar silinir (bulutta geçmiş tutulmaz).
//! - Çek: kullanıcının tüm cihazları ve son durumları (RLS sadece kendi satırlarını döndürür).
//!
//! Buluta giden: cihaz adı/işletim sistemi, kota yüzdeleri, oturum başlığı + klasörü + etkinlik zamanı.
//! Gitmeyen: giriş bilgileri, sohbet içeriği, token olayları.

use crate::model::Snapshot;
use crate::settings::{SyncBackend, SyncSettings};
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Duration, Utc};
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSession {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix saniye.
    pub expires_at: i64,
    pub user_id: String,
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceIdentity {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteWindow {
    pub provider: String,
    pub profile: String,
    pub account: Option<String>,
    pub kind: String,
    pub label: Option<String>,
    pub used_percent: Option<f64>,
    pub tokens_used: Option<i64>,
    pub resets_at: Option<DateTime<Utc>>,
    pub source: Option<String>,
    pub observed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteSession {
    pub provider: String,
    pub profile: String,
    pub session_id: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub origin: Option<String>,
    pub model: Option<String>,
    pub active: bool,
    pub last_activity: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub os: Option<String>,
    pub app_version: Option<String>,
    pub last_seen: DateTime<Utc>,
    /// Son 2 dakikada senkron yaptıysa açık kabul edilir.
    pub online: bool,
    pub this_device: bool,
    pub windows: Vec<RemoteWindow>,
    pub sessions: Vec<RemoteSession>,
    /// Bu cihazda devir hedefi olabilecek profiller.
    pub profiles: Vec<DeviceProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DeviceProfile {
    pub id: String,
    pub label: String,
    /// Komutu kurulu mu (devir hedefi olabilir mi)?
    pub available: bool,
    /// "e-posta · plan" (ayarlarda kapatılabilir).
    #[serde(default)]
    pub account: Option<String>,
}

/// Buluttaki devir kaydı.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteHandoff {
    pub id: String,
    pub from_device_id: String,
    pub to_device_id: String,
    pub from_provider: String,
    pub from_profile: String,
    pub session_id: String,
    pub session_title: Option<String>,
    pub to_profile: String,
    pub cwd: Option<String>,
    pub status: String,
    pub package: Option<String>,
    pub error: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncStatus {
    pub configured: bool,
    pub signed_in: bool,
    pub email: Option<String>,
    pub last_sync: Option<DateTime<Utc>>,
    pub error: Option<String>,
    pub devices: Vec<RemoteDevice>,
    /// Uçtan uca şifreleme parolası bu cihazda girildi mi?
    pub has_key: bool,
    #[serde(default)]
    pub backend: SyncBackend,
}

fn profiles_for_sync(snap: &Snapshot) -> Vec<DeviceProfile> {
    let share = crate::settings::Settings::load().sync_account_details;
    let mut v = local_profiles();
    for p in &mut v {
        if let Some(a) = snap.providers.iter().find(|s| s.profile_id == p.id).and_then(|s| s.account.as_ref()).filter(|_| share) {
            let who = a.email.clone().or(a.note.clone()).or(a.account_id.as_ref().map(|i| format!("hesap {i}")));
            let line = [who, a.plan.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            p.account = (!line.is_empty()).then_some(line);
        }
    }
    v
}

/// Bu cihazın devir hedefi olabilecek profilleri.
pub fn local_profiles() -> Vec<DeviceProfile> {
    crate::profiles::all()
        .into_iter()
        .map(|p| DeviceProfile {
            available: crate::handoff::target_available(&p),
            label: crate::handoff::profile_label(&p),
            id: p.id,
            account: None,
        })
        .collect()
}

// ---- yerel dosyalar ----

fn session_path() -> PathBuf {
    crate::data_dir().join("sync-session.json")
}

pub fn load_session() -> Option<AuthSession> {
    serde_json::from_str(&std::fs::read_to_string(session_path()).ok()?).ok()
}

fn save_session(s: &AuthSession) -> Result<()> {
    std::fs::create_dir_all(crate::data_dir())?;
    let p = session_path();
    std::fs::write(&p, serde_json::to_string(s)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn sign_out() -> Result<()> {
    let p = session_path();
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

/// Bu kurulumun kalıcı cihaz kimliği.
pub fn device_identity() -> Result<DeviceIdentity> {
    let p = crate::data_dir().join("device.json");
    if let Some(d) = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        return Ok(d);
    }
    let d = DeviceIdentity { id: uuid::Uuid::new_v4().to_string() };
    std::fs::create_dir_all(crate::data_dir())?;
    std::fs::write(&p, serde_json::to_string(&d)?)?;
    Ok(d)
}

// ---- arka uçlar ----

/// Supabase (GoTrue + PostgREST).
pub struct Supa {
    base: String,
    key: String,
}

fn http_err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    ["msg", "message", "error_description", "error"]
                        .iter()
                        .find_map(|k| v[*k].as_str().map(String::from))
                })
                .unwrap_or(body);
            anyhow!("Supabase {code}: {msg}")
        }
        e => anyhow!("Supabase'e bağlanılamadı: {e}"),
    }
}

impl Supa {
    fn req(&self, method: &str, path: &str, token: Option<&str>) -> ureq::Request {
        let bearer = format!("Bearer {}", token.unwrap_or(&self.key));
        ureq::request(method, &format!("{}{}", self.base, path))
            .timeout(std::time::Duration::from_secs(10))
            .set("apikey", &self.key)
            .set("Authorization", &bearer)
            .set("Content-Type", "application/json")
    }

    fn store_token_response(v: Value) -> Result<AuthSession> {
        let s = AuthSession {
            access_token: v["access_token"].as_str().ok_or_else(|| anyhow!("yanıtta access_token yok"))?.into(),
            refresh_token: v["refresh_token"].as_str().unwrap_or_default().into(),
            expires_at: v["expires_at"]
                .as_i64()
                .unwrap_or_else(|| Utc::now().timestamp() + v["expires_in"].as_i64().unwrap_or(3600)),
            user_id: v["user"]["id"].as_str().unwrap_or_default().into(),
            email: v["user"]["email"].as_str().map(String::from),
        };
        save_session(&s)?;
        Ok(s)
    }

    /// Geçerli erişim anahtarı; süresi dolmak üzereyse yeniler.
    fn token(&self) -> Result<AuthSession> {
        let s = load_session().ok_or_else(|| anyhow!("giriş yapılmadı"))?;
        if s.expires_at - 120 > Utc::now().timestamp() {
            return Ok(s);
        }
        let v: Value = self
            .req("POST", "/auth/v1/token?grant_type=refresh_token", None)
            .send_json(json!({ "refresh_token": s.refresh_token }))
            .map_err(|e| {
                let e = http_err(e);
                if e.to_string().contains(" 400") || e.to_string().contains(" 401") {
                    let _ = sign_out();
                    anyhow!("oturum süresi doldu, tekrar giriş yapın")
                } else {
                    e
                }
            })?
            .into_json()?;
        Self::store_token_response(v)
    }

    fn get(&self, path: &str) -> Result<Vec<Value>> {
        let t = self.token()?.access_token;
        let v: Value = self.req("GET", path, Some(&t)).call().map_err(http_err)?.into_json()?;
        Ok(v.as_array().cloned().unwrap_or_default())
    }
}

/// "Bağlantıyı dene" için: oturum açmadan, yalnız anonim anahtarla tabloyu yoklar.
pub(crate) fn supabase_probe(cfg: &SyncSettings, table: &str) -> Result<()> {
    let client = Client::new(cfg)?; // adres / anahtar biçimi; ağ kullanmaz
    let e = match client.supa()?.req("GET", &format!("/rest/v1/{table}?select=*&limit=0"), None).call() {
        Ok(r) => {
            // Yanlış adres bir web sayfası döndürebilir.
            return match r.into_json::<Value>() {
                Ok(Value::Array(_)) => Ok(()),
                _ => Err(crate::synccheck::DbFailure { code: Some("404".into()), message: "Supabase 404: REST yanıtı gelmedi".into() }.into()),
            };
        }
        Err(e) => e,
    };
    let (code, message) = match e {
        ureq::Error::Status(status, r) => {
            let body: Value = serde_json::from_str(&r.into_string().unwrap_or_default()).unwrap_or_default();
            let code = body["code"].as_str().filter(|c| !c.is_empty()).map(String::from).unwrap_or_else(|| status.to_string());
            (Some(code), format!("Supabase {status}: {}", body["message"].as_str().unwrap_or("yanıt anlaşılamadı")))
        }
        e => (None, format!("Supabase'e bağlanılamadı: {e}")),
    };
    Err(crate::synccheck::DbFailure { code, message }.into())
}

enum Inner {
    Supa(Supa),
    Pg(crate::pg::Pg),
    Mssql(crate::mssql::Mssql),
    Mongo(crate::mongo::Mongo),
}

/// Sorgu kalıpları (her arka uç kendi diline çevirir).
enum Q<'a> {
    /// Benden paket istenen / bana gelen devirler.
    HandoffInbox(&'a str),
    /// Bana gelen, çalıştırılmamış komutlar.
    CommandsForMe(&'a str),
    /// Gönderdiğim, sonuçlanmış komutlar.
    MyCommandResults(&'a str),
}

pub struct Client {
    inner: Inner,
}

impl Client {
    pub fn new(cfg: &SyncSettings) -> Result<Self> {
        Ok(Self {
            inner: match cfg.backend {
                SyncBackend::Supabase => {
                    let base = cfg.supabase_url.trim().trim_end_matches('/').to_string();
                    if !(base.starts_with("https://") || base.starts_with("http://127.0.0.1") || base.starts_with("http://localhost")) {
                        bail!("Supabase adresi https:// ile başlamalı");
                    }
                    if cfg.supabase_anon_key.trim().is_empty() {
                        bail!("Supabase anahtarı boş");
                    }
                    Inner::Supa(Supa { base, key: cfg.supabase_anon_key.trim().to_string() })
                }
                SyncBackend::Postgres => Inner::Pg(crate::pg::Pg::connect(&cfg.postgres_url, &cfg.workspace)?),
                SyncBackend::Mssql => Inner::Mssql(crate::mssql::Mssql::connect(&cfg.mssql, &cfg.workspace)?),
                SyncBackend::Mongo => Inner::Mongo(crate::mongo::Mongo::connect(&cfg.mongo, &cfg.workspace)?),
            },
        })
    }

    fn supa(&self) -> Result<&Supa> {
        match &self.inner {
            Inner::Supa(s) => Ok(s),
            Inner::Pg(_) | Inner::Mssql(_) | Inner::Mongo(_) => bail!("bu işlem yalnızca Supabase'de var"),
        }
    }

    // ---- giriş (yalnızca Supabase) ----

    /// E-postaya 6 haneli giriş kodu gönderir (hesap yoksa oluşturur).
    pub fn send_code(&self, email: &str) -> Result<()> {
        self.supa()?
            .req("POST", "/auth/v1/otp", None)
            .send_json(json!({ "email": email.trim(), "create_user": true }))
            .map_err(http_err)?;
        Ok(())
    }

    pub fn verify_code(&self, email: &str, code: &str) -> Result<AuthSession> {
        let v: Value = self
            .supa()?
            .req("POST", "/auth/v1/verify", None)
            .send_json(json!({ "type": "email", "email": email.trim(), "token": code.trim() }))
            .map_err(http_err)?
            .into_json()?;
        Supa::store_token_response(v)
    }

    /// Kullanıcı / çalışma alanı kimliği.
    pub fn user_id(&self) -> Result<String> {
        match &self.inner {
            Inner::Supa(s) => Ok(s.token()?.user_id),
            Inner::Pg(p) => Ok(p.user_id.clone()),
            Inner::Mssql(m) => Ok(m.user_id.clone()),
            Inner::Mongo(m) => Ok(m.user_id.clone()),
        }
    }

    // ---- düşük düzey işlemler ----

    fn upsert(&self, table: &str, conflict: &str, rows: Vec<Value>) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        match &self.inner {
            Inner::Supa(s) => {
                let t = s.token()?.access_token;
                s.req("POST", &format!("/rest/v1/{table}?on_conflict={conflict}"), Some(&t))
                    .set("Prefer", "resolution=merge-duplicates,return=minimal")
                    .send_json(Value::Array(rows))
                    .map_err(http_err)?;
                Ok(())
            }
            Inner::Pg(p) => p.insert(table, &rows, Some(&conflict.split(',').collect::<Vec<_>>())),
            Inner::Mssql(m) => m.insert(table, &rows, Some(&conflict.split(',').collect::<Vec<_>>())),
            Inner::Mongo(m) => m.insert(table, &rows, Some(&conflict.split(',').collect::<Vec<_>>())),
        }
    }

    fn insert(&self, table: &str, row: Value) -> Result<()> {
        match &self.inner {
            Inner::Supa(s) => {
                let t = s.token()?.access_token;
                s.req("POST", &format!("/rest/v1/{table}"), Some(&t))
                    .set("Prefer", "return=minimal")
                    .send_json(row)
                    .map_err(http_err)?;
                Ok(())
            }
            Inner::Pg(p) => p.insert(table, &[row], None),
            Inner::Mssql(m) => m.insert(table, &[row], None),
            Inner::Mongo(m) => m.insert(table, &[row], None),
        }
    }

    fn delete_stale(&self, table: &str, device: &str, before: &str) -> Result<()> {
        match &self.inner {
            Inner::Supa(s) => {
                let t = s.token()?.access_token;
                let q = format!("/rest/v1/{table}?device_id=eq.{device}&synced_at=lt.{}", before.replace('+', "%2B").replace(':', "%3A"));
                s.req("DELETE", &q, Some(&t)).call().map_err(http_err)?;
                Ok(())
            }
            Inner::Pg(p) => p.delete_stale(table, device, before),
            Inner::Mssql(m) => m.delete_stale(table, device, before),
            Inner::Mongo(m) => m.delete_stale(table, device, before),
        }
    }

    fn select_all(&self, table: &str) -> Result<Vec<Value>> {
        match &self.inner {
            Inner::Supa(s) => s.get(&match table {
                "devices" => "/rest/v1/devices?select=id,name,os,app_version,last_seen,profiles&order=last_seen.desc".to_string(),
                "sessions" => "/rest/v1/sessions?select=*&order=last_activity.desc.nullslast&limit=500".to_string(),
                t => format!("/rest/v1/{t}?select=*"),
            }),
            Inner::Pg(p) => p.select(
                table,
                "",
                match table {
                    "devices" => "last_seen desc",
                    "sessions" => "last_activity desc nulls last limit 500",
                    _ => "1",
                },
                &[],
            ),
            Inner::Mssql(m) => {
                let (order, top) = match table {
                    "devices" => ("last_seen desc", None),
                    // SQL Server'da azalan sıralamada boşlar zaten sonda.
                    "sessions" => ("last_activity desc", Some(500)),
                    _ => ("", None),
                };
                m.select(table, "", order, top, &[])
            }
            Inner::Mongo(m) => {
                let (sort, limit) = match table {
                    "devices" => (doc! { "last_seen": -1 }, None),
                    // Azalan sıralamada boşlar zaten sonda.
                    "sessions" => (doc! { "last_activity": -1 }, Some(500)),
                    _ => (doc! { "_id": 1 }, None),
                };
                m.select(table, doc! {}, sort, limit)
            }
        }
    }

    fn query(&self, q: Q) -> Result<Vec<Value>> {
        match (&self.inner, q) {
            (Inner::Supa(s), Q::HandoffInbox(me)) => s.get(&format!(
                "/rest/v1/handoffs?select=*&or=(and(from_device_id.eq.{me},status.eq.requested),and(to_device_id.eq.{me},status.eq.pending))&order=created_at"
            )),
            (Inner::Supa(s), Q::CommandsForMe(me)) => s.get(&format!("/rest/v1/commands?select=*&to_device_id=eq.{me}&status=eq.pending&order=created_at")),
            (Inner::Supa(s), Q::MyCommandResults(me)) => {
                s.get(&format!("/rest/v1/commands?select=*&from_device_id=eq.{me}&status=in.(done,failed)&order=created_at"))
            }
            (Inner::Pg(p), Q::HandoffInbox(me)) => p.select(
                "handoffs",
                "(from_device_id=$2::text::uuid and status='requested') or (to_device_id=$2::text::uuid and status='pending')",
                "created_at",
                &[me],
            ),
            (Inner::Pg(p), Q::CommandsForMe(me)) => p.select("commands", "to_device_id=$2::text::uuid and status='pending'", "created_at", &[me]),
            (Inner::Pg(p), Q::MyCommandResults(me)) => {
                p.select("commands", "from_device_id=$2::text::uuid and status in ('done','failed')", "created_at", &[me])
            }
            (Inner::Mssql(m), Q::HandoffInbox(me)) => m.select(
                "handoffs",
                "(from_device_id=@P2 and status=N'requested') or (to_device_id=@P2 and status=N'pending')",
                "created_at",
                None,
                &[me],
            ),
            (Inner::Mssql(m), Q::CommandsForMe(me)) => m.select("commands", "to_device_id=@P2 and status=N'pending'", "created_at", None, &[me]),
            (Inner::Mssql(m), Q::MyCommandResults(me)) => {
                m.select("commands", "from_device_id=@P2 and status in (N'done',N'failed')", "created_at", None, &[me])
            }
            (Inner::Mongo(m), Q::HandoffInbox(me)) => m.select("handoffs", crate::mongo::handoff_inbox(me), doc! { "created_at": 1 }, None),
            (Inner::Mongo(m), Q::CommandsForMe(me)) => m.select("commands", crate::mongo::commands_for_me(me), doc! { "created_at": 1 }, None),
            (Inner::Mongo(m), Q::MyCommandResults(me)) => m.select("commands", crate::mongo::my_command_results(me), doc! { "created_at": 1 }, None),
        }
    }

    fn patch(&self, table: &str, id: &str, body: Value) -> Result<()> {
        match &self.inner {
            Inner::Supa(s) => {
                let t = s.token()?.access_token;
                s.req("PATCH", &format!("/rest/v1/{table}?id=eq.{id}"), Some(&t))
                    .set("Prefer", "return=minimal")
                    .send_json(body)
                    .map_err(http_err)?;
                Ok(())
            }
            Inner::Pg(p) => p.update(table, id, &body),
            Inner::Mssql(m) => m.update(table, id, &body),
            Inner::Mongo(m) => m.update(table, id, &body),
        }
    }

    fn delete(&self, table: &str, id: &str) -> Result<()> {
        match &self.inner {
            Inner::Supa(s) => {
                let t = s.token()?.access_token;
                s.req("DELETE", &format!("/rest/v1/{table}?id=eq.{id}"), Some(&t)).call().map_err(http_err)?;
                Ok(())
            }
            Inner::Pg(p) => p.delete(table, id),
            Inner::Mssql(m) => m.delete(table, id),
            Inner::Mongo(m) => m.delete(table, id),
        }
    }

    // ---- durum ----

    /// Bu cihazın anlık durumunu yazar.
    pub fn push(&self, snap: &Snapshot) -> Result<()> {
        let user = self.user_id()?;
        let dev = device_identity()?;
        let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        self.upsert(
            "devices",
            "id",
            vec![json!({
                "id": dev.id,
                "user_id": user,
                "name": snap.device,
                "os": std::env::consts::OS,
                "app_version": env!("CARGO_PKG_VERSION"),
                "last_seen": now,
                "profiles": profiles_for_sync(snap),
            })],
        )?;

        let mut windows = vec![];
        let mut sessions = vec![];
        for p in &snap.providers {
            for w in &p.windows {
                let key = format!(
                    "{}|{}|{}|{}",
                    p.profile_id,
                    w.account.as_deref().unwrap_or(""),
                    w.kind.as_str(),
                    w.label.as_deref().unwrap_or("")
                );
                windows.push(json!({
                    "device_id": dev.id, "user_id": user, "window_key": key,
                    "provider": p.id, "profile": p.profile_id, "account": w.account,
                    "kind": w.kind.as_str(), "label": w.label, "used_percent": w.used_percent,
                    "tokens_used": w.tokens_used, "resets_at": w.resets_at, "source": w.source,
                    "observed_at": w.observed_at, "synced_at": now,
                }));
            }
            for s in p.sessions.iter().take(30) {
                sessions.push(json!({
                    "device_id": dev.id, "user_id": user, "provider": p.id,
                    "profile": p.profile_id, "session_id": s.id, "title": s.title, "cwd": s.cwd,
                    "origin": s.origin, "model": s.model, "active": s.active,
                    "last_activity": s.last_activity, "synced_at": now,
                }));
            }
        }
        // Aynı oturum iki profilde görünebilir (ör. aynı dizin) — anahtar tekrarını önle.
        let mut seen = std::collections::HashSet::new();
        sessions.retain(|s| seen.insert(format!("{}|{}", s["provider"], s["session_id"])));
        let mut seen = std::collections::HashSet::new();
        windows.retain(|w| seen.insert(w["window_key"].to_string()));

        self.upsert("usage_snapshots", "device_id,window_key", windows)?;
        self.upsert("sessions", "device_id,provider,session_id", sessions)?;
        self.delete_stale("usage_snapshots", &dev.id, &now)?;
        self.delete_stale("sessions", &dev.id, &now)?;
        Ok(())
    }

    /// Kullanıcının tüm cihazlarını son durumlarıyla getirir.
    pub fn pull(&self) -> Result<Vec<RemoteDevice>> {
        let me = device_identity()?.id;
        let devices = self.select_all("devices")?;
        let windows = self.select_all("usage_snapshots")?;
        let sessions = self.select_all("sessions")?;

        let mut by_dev: BTreeMap<String, (Vec<RemoteWindow>, Vec<RemoteSession>)> = BTreeMap::new();
        for w in windows {
            let id = w["device_id"].as_str().unwrap_or_default().to_string();
            if let Ok(rw) = serde_json::from_value::<RemoteWindow>(w) {
                by_dev.entry(id).or_default().0.push(rw);
            }
        }
        for s in sessions {
            let id = s["device_id"].as_str().unwrap_or_default().to_string();
            if let Ok(rs) = serde_json::from_value::<RemoteSession>(s) {
                by_dev.entry(id).or_default().1.push(rs);
            }
        }
        let online_after = Utc::now() - Duration::minutes(2);
        Ok(devices
            .into_iter()
            .filter_map(|d| {
                let id = d["id"].as_str()?.to_string();
                let last_seen = DateTime::parse_from_rfc3339(d["last_seen"].as_str()?).ok()?.with_timezone(&Utc);
                let (windows, sessions) = by_dev.remove(&id).unwrap_or_default();
                Some(RemoteDevice {
                    this_device: id == me,
                    online: last_seen >= online_after,
                    id,
                    name: d["name"].as_str().unwrap_or("?").into(),
                    os: d["os"].as_str().map(String::from),
                    app_version: d["app_version"].as_str().map(String::from),
                    last_seen,
                    windows,
                    sessions,
                    profiles: serde_json::from_value(d["profiles"].clone()).unwrap_or_default(),
                })
            })
            .collect())
    }

    /// Bu cihazı listeden siler.
    pub fn forget_device(&self, id: &str) -> Result<()> {
        self.delete("devices", id)
    }

    // ---- cihazlar arası devir ----

    /// Bu cihazdaki bir oturumu başka cihaza gönderir (paket şifreli).
    pub fn send_handoff(&self, p: &crate::handoff::Prepared, to_device: &str, to_profile: &str) -> Result<()> {
        let key = crate::crypto::load_key().ok_or_else(|| anyhow!("önce uçtan uca şifreleme parolasını girin"))?;
        let me = device_identity()?.id;
        self.insert(
            "handoffs",
            json!({
                "user_id": self.user_id()?,
                "from_device_id": me, "to_device_id": to_device,
                "from_provider": p.from_provider, "from_profile": p.from_profile,
                "session_id": p.session_id, "session_title": p.session_title,
                "to_profile": to_profile, "cwd": p.cwd, "status": "pending",
                "package": crate::crypto::encrypt(&key, &p.package)?,
            }),
        )
    }

    /// Başka cihazdaki bir oturumun bu cihaza devredilmesini ister; kaynak cihaz paketi hazırlayıp gönderir.
    pub fn request_handoff(&self, from_device: &str, s: &RemoteSession, to_profile: &str) -> Result<()> {
        if !crate::crypto::has_key() {
            bail!("önce uçtan uca şifreleme parolasını girin");
        }
        let me = device_identity()?.id;
        self.insert(
            "handoffs",
            json!({
                "user_id": self.user_id()?,
                "from_device_id": from_device, "to_device_id": me,
                "from_provider": s.provider, "from_profile": s.profile,
                "session_id": s.session_id, "session_title": s.title,
                "to_profile": to_profile, "cwd": s.cwd, "status": "requested",
            }),
        )
    }

    /// Bu cihazı ilgilendiren devirler: (benden paket istenenler, bana gelen hazır paketler).
    pub fn handoff_inbox(&self) -> Result<(Vec<RemoteHandoff>, Vec<RemoteHandoff>)> {
        let me = device_identity()?.id;
        let rows: Vec<RemoteHandoff> = self.query(Q::HandoffInbox(&me))?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
        Ok(rows.into_iter().partition(|h| h.status == "requested"))
    }

    pub fn update_handoff(&self, id: &str, status: &str, package: Option<String>, error: Option<String>) -> Result<()> {
        let mut body = json!({ "status": status, "updated_at": Utc::now(), "error": error });
        if let Some(p) = package {
            body["package"] = json!(p);
        }
        self.patch("handoffs", id, body)
    }

    /// Kaynak cihaz olarak bir isteği karşılar: paketi hazırla, şifrele, yükle.
    pub fn fulfill_request(&self, h: &RemoteHandoff, to_label: &str) -> Result<()> {
        let key = crate::crypto::load_key().ok_or_else(|| anyhow!("bu cihazda şifreleme parolası girilmemiş"))?;
        match crate::handoff::prepare(&h.from_profile, &h.session_id, to_label) {
            Ok(p) => self.update_handoff(&h.id, "pending", Some(crate::crypto::encrypt(&key, &p.package)?), None),
            Err(e) => self.update_handoff(&h.id, "failed", None, Some(e.to_string())),
        }
    }

    /// Hedef cihaz olarak gelen paketi çözer ve başlatır.
    pub fn accept(&self, h: &RemoteHandoff, mode: &str) -> Result<crate::handoff::HandoffResult> {
        let key = crate::crypto::load_key().ok_or_else(|| anyhow!("bu cihazda şifreleme parolası girilmemiş"))?;
        let res = h
            .package
            .as_deref()
            .ok_or_else(|| anyhow!("paket boş"))
            .and_then(|pkg| crate::crypto::decrypt(&key, pkg))
            .and_then(|package| {
                let p = crate::handoff::Prepared {
                    from_profile: h.from_profile.clone(),
                    from_provider: h.from_provider.clone(),
                    session_id: h.session_id.clone(),
                    session_title: h.session_title.clone(),
                    cwd: h.cwd.clone(),
                    package,
                };
                crate::handoff::launch_package(&p, &h.to_profile, mode)
            });
        match &res {
            Ok(_) => self.update_handoff(&h.id, "launched", None, None)?,
            Err(e) => self.update_handoff(&h.id, "failed", None, Some(e.to_string()))?,
        }
        res
    }

    // ---- sohbetlere uzaktan komut ----

    /// Başka cihazdaki bir sohbete komut gönderir ("open" ya da şifreli "message").
    pub fn send_command(&self, to_device: &str, s: &RemoteSession, kind: &str, text: Option<&str>, allow_edits: bool) -> Result<String> {
        let me = device_identity()?.id;
        let payload = match text {
            Some(t) => {
                let key = crate::crypto::load_key().ok_or_else(|| anyhow!("önce uçtan uca şifreleme parolasını girin"))?;
                Some(crate::crypto::encrypt(&key, t)?)
            }
            None => None,
        };
        let id = uuid::Uuid::new_v4().to_string();
        self.insert(
            "commands",
            json!({
                "id": id, "user_id": self.user_id()?,
                "from_device_id": me, "to_device_id": to_device,
                "provider": s.provider, "profile": s.profile, "session_id": s.session_id, "cwd": s.cwd,
                "kind": kind, "allow_edits": allow_edits, "payload": payload, "status": "pending",
            }),
        )?;
        Ok(id)
    }

    pub fn commands_for_me(&self) -> Result<Vec<RemoteCommand>> {
        let me = device_identity()?.id;
        Ok(self.query(Q::CommandsForMe(&me))?.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
    }

    pub fn update_command(&self, id: &str, status: &str, result: Option<&str>, error: Option<String>) -> Result<()> {
        let result = match result {
            Some(r) => {
                let key = crate::crypto::load_key().ok_or_else(|| anyhow!("şifreleme anahtarı yok"))?;
                Some(crate::crypto::encrypt(&key, r)?)
            }
            None => None,
        };
        self.patch("commands", id, json!({ "status": status, "result": result, "error": error, "updated_at": Utc::now() }))
    }

    /// Gönderdiğim komutların sonuçları (çözülmüş); okunanlar buluttan silinir.
    pub fn take_command_results(&self) -> Result<Vec<CommandResult>> {
        let me = device_identity()?.id;
        let key = crate::crypto::load_key();
        let mut out = vec![];
        for v in self.query(Q::MyCommandResults(&me))? {
            let Ok(c) = serde_json::from_value::<RemoteCommand>(v) else { continue };
            let output = match (&c.result, &key) {
                (Some(r), Some(k)) => crate::crypto::decrypt(k, r).ok(),
                _ => None,
            };
            out.push(CommandResult { id: c.id.clone(), session_id: c.session_id.clone(), ok: c.status == "done", output, error: c.error.clone() });
            let _ = self.delete("commands", &c.id);
        }
        Ok(out)
    }

    /// Kullanıcı ilk girişte parolayı girer: anahtar türetilip kaydedilir.
    pub fn set_passphrase(&self, passphrase: &str) -> Result<()> {
        let key = crate::crypto::derive_key(passphrase, &self.user_id()?)?;
        crate::crypto::save_key(&key)
    }
}

/// Buluttaki komut kaydı.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteCommand {
    pub id: String,
    pub from_device_id: String,
    pub to_device_id: String,
    pub provider: String,
    pub profile: String,
    pub session_id: String,
    pub cwd: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub allow_edits: bool,
    pub payload: Option<String>,
    pub status: String,
    pub result: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandResult {
    pub id: String,
    pub session_id: String,
    pub ok: bool,
    pub output: Option<String>,
    pub error: Option<String>,
}

/// Ayarlar + oturum durumuna göre gönder/çek; hata olursa durumda raporlar.
pub fn run(snap: &Snapshot, cfg: Option<&SyncSettings>, prev: &SyncStatus) -> SyncStatus {
    let mut st = SyncStatus { configured: cfg.is_some(), last_sync: prev.last_sync, has_key: crate::crypto::has_key(), ..Default::default() };
    let Some(cfg) = cfg else { return st };
    st.backend = cfg.backend;
    if cfg.backend != SyncBackend::Supabase {
        // Kendi veritabanında giriş yok: çalışma alanı adı kimliktir.
        st.signed_in = true;
        st.email = Some(format!("çalışma alanı: {}", cfg.workspace));
    } else {
        let sess = load_session();
        st.signed_in = sess.is_some();
        st.email = sess.and_then(|s| s.email);
    }
    if !st.signed_in {
        return st;
    }
    let res = Client::new(cfg).and_then(|c| {
        c.push(snap)?;
        c.pull()
    });
    match res {
        Ok(devs) => {
            st.devices = devs;
            st.last_sync = Some(Utc::now());
        }
        Err(e) => {
            st.error = Some(e.to_string());
            st.devices = prev.devices.clone();
            if cfg.backend == SyncBackend::Supabase {
                st.signed_in = load_session().is_some();
            }
        }
    }
    st
}
