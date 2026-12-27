//! MongoDB senkron arka ucu (Atlas ya da kendi sunucunuz).
//!
//! Her tablo aynı adlı koleksiyondur; belgeler Supabase / Postgres satırlarıyla aynı alanları taşır ve
//! her sorgu çalışma alanı kimliğine (`user_id`) göre süzülür. Zaman alanları BSON tarihi olarak
//! saklanır (sıralama ve karşılaştırma doğru olsun), okunurken RFC 3339 dizesine çevrilir.
//! Postgres'in şemayla yaptığı işler (varsayılan değerler, cihaz silinince bağlı kayıtlar) burada yapılır.

use crate::settings::MongoSettings;
use crate::synccheck::DbFailure;
use anyhow::{anyhow, bail, Result};
use chrono::SecondsFormat;
use mongodb::bson::{doc, Bson, DateTime, Document};
use mongodb::error::{Error, ErrorKind, WriteFailure};
use mongodb::options::{ClientOptions, IndexOptions};
use mongodb::sync::{Client, Collection, Database};
use mongodb::IndexModel;
use serde_json::Value;
use std::time::Duration;

pub struct Mongo {
    db: Database,
    pub user_id: String,
}

const DEFAULT_DATABASE: &str = "takip";
/// Her koleksiyondaki benzersiz indeksin adı.
const KEY_INDEX: &str = "takip_key";
const TIME_FIELDS: &[&str] = &["last_seen", "resets_at", "observed_at", "synced_at", "last_activity", "created_at", "updated_at"];

/// Koleksiyon → `user_id`'den sonraki birincil anahtar alanları.
const TABLES: &[(&str, &[&str])] = &[
    ("devices", &["id"]),
    ("usage_snapshots", &["device_id", "window_key"]),
    ("sessions", &["device_id", "provider", "session_id"]),
    ("handoffs", &["id"]),
    ("commands", &["id"]),
];

fn table(t: &str) -> Result<(&'static str, &'static [&'static str])> {
    TABLES.iter().find(|x| x.0 == t).copied().ok_or_else(|| anyhow!("bilinmeyen tablo {t}"))
}

fn mongo_err(e: Error) -> anyhow::Error {
    let code = match &*e.kind {
        // Ayar hatası: sunucuya gidilmedi.
        ErrorKind::InvalidArgument { .. } => return anyhow!("MongoDB ayarı geçersiz: {}", e.kind),
        ErrorKind::Authentication { .. } => Some(18),
        ErrorKind::Command(c) => Some(c.code),
        ErrorKind::Write(WriteFailure::WriteError(w)) => Some(w.code),
        _ => None,
    };
    let message = match code {
        Some(_) => format!("MongoDB: {}", e.kind),
        None => format!("MongoDB'ye bağlanılamadı: {}", e.kind),
    };
    DbFailure { code: code.map(|c| c.to_string()), message }.into()
}

// ---- belge kurma (saf) ----

fn to_bson(key: &str, v: &Value) -> Bson {
    match v {
        Value::Null => Bson::Null,
        Value::Bool(b) => Bson::Boolean(*b),
        Value::Number(n) => n.as_i64().map(Bson::Int64).unwrap_or_else(|| Bson::Double(n.as_f64().unwrap_or_default())),
        Value::String(s) if TIME_FIELDS.contains(&key) => {
            DateTime::parse_rfc3339_str(s).map(Bson::DateTime).unwrap_or_else(|_| Bson::String(s.clone()))
        }
        Value::String(s) => Bson::String(s.clone()),
        Value::Array(a) => Bson::Array(a.iter().map(|x| to_bson("", x)).collect()),
        Value::Object(o) => Bson::Document(o.iter().map(|(k, x)| (k.clone(), to_bson(k, x))).collect()),
    }
}

fn to_doc(row: &Value) -> Result<Document> {
    let o = row.as_object().ok_or_else(|| anyhow!("satır nesne değil"))?;
    Ok(o.iter().map(|(k, v)| (k.clone(), to_bson(k, v))).collect())
}

fn to_json(v: Bson) -> Value {
    match v {
        Bson::Boolean(b) => b.into(),
        Bson::Int32(n) => n.into(),
        Bson::Int64(n) => n.into(),
        Bson::Double(n) => n.into(),
        Bson::String(s) => s.into(),
        Bson::DateTime(d) => chrono::DateTime::from_timestamp_millis(d.timestamp_millis()).map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true)).into(),
        Bson::Array(a) => Value::Array(a.into_iter().map(to_json).collect()),
        Bson::Document(d) => Value::Object(d.into_iter().map(|(k, v)| (k, to_json(v))).collect()),
        _ => Value::Null,
    }
}

/// Postgres'te sütun varsayılanı olan alanlar.
fn with_defaults(t: &str, mut d: Document, now: DateTime) -> Document {
    if t == "handoffs" || t == "commands" {
        if !d.contains_key("id") {
            d.insert("id", uuid::Uuid::new_v4().to_string());
        }
        for k in ["created_at", "updated_at"] {
            if !d.contains_key(k) {
                d.insert(k, now);
            }
        }
    }
    d
}

/// Çakışma alanlarından süzgeç; her zaman `user_id` ile başlar.
fn key_filter(user_id: &str, row: &Document, keys: &[&str]) -> Result<Document> {
    let mut f = doc! { "user_id": user_id };
    for k in keys {
        match row.get(k) {
            Some(Bson::String(s)) => f.insert(*k, s.clone()),
            _ => bail!("çakışma alanı satırda yok: {k}"),
        };
    }
    Ok(f)
}

/// Toplu upsert için `update` komutu (tek gidiş-dönüş; MongoDB 8 öncesinde de çalışır).
fn upsert_command(t: &str, user_id: &str, rows: &[Value], keys: &[&str]) -> Result<Document> {
    let updates = rows
        .iter()
        .map(|row| {
            let mut d = to_doc(row)?;
            d.insert("user_id", user_id);
            let q = key_filter(user_id, &d, keys)?;
            Ok(Bson::Document(doc! { "q": q, "u": { "$set": d }, "upsert": true }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(doc! { "update": t, "updates": updates, "ordered": true })
}

/// `update` komutu yazma hatalarını yanıtın içinde döndürür.
fn write_errors(reply: &Document) -> Result<()> {
    let first = reply.get_array("writeErrors").ok().and_then(|a| a.first()).and_then(Bson::as_document);
    let Some(e) = first.or_else(|| reply.get_document("writeConcernError").ok()) else { return Ok(()) };
    let code = e.get_i32("code").ok().map(|c| c.to_string());
    let message = format!("MongoDB: {}", e.get_str("errmsg").unwrap_or("yazılamadı"));
    Err(DbFailure { code, message }.into())
}

pub(crate) fn handoff_inbox(me: &str) -> Document {
    doc! { "$or": [ { "from_device_id": me, "status": "requested" }, { "to_device_id": me, "status": "pending" } ] }
}

pub(crate) fn commands_for_me(me: &str) -> Document {
    doc! { "to_device_id": me, "status": "pending" }
}

pub(crate) fn my_command_results(me: &str) -> Document {
    doc! { "from_device_id": me, "status": { "$in": ["done", "failed"] } }
}

/// Ayardaki ad; boşsa adresteki veritabanı; o da yoksa `takip`.
fn database_name(configured: &str, from_uri: Option<&str>) -> String {
    let c = configured.trim();
    if c.is_empty() { from_uri.filter(|d| !d.is_empty()).unwrap_or(DEFAULT_DATABASE) } else { c }.to_string()
}

impl Mongo {
    /// Bağlanır ve `ping` ile sunucuyu (kimlik doğrulama dahil) yoklar.
    pub fn connect(cfg: &MongoSettings, workspace: &str) -> Result<Self> {
        let uri = cfg.uri.trim();
        if !(uri.starts_with("mongodb://") || uri.starts_with("mongodb+srv://")) {
            bail!("adres mongodb://kullanici:parola@sunucu:27017 ya da mongodb+srv://… biçiminde olmalı");
        }
        if workspace.trim().is_empty() {
            bail!("çalışma alanı adı boş olamaz");
        }
        if cfg.database.trim().contains(['/', '\\', '.', ' ', '"', '$']) {
            bail!("veritabanı adında boşluk, nokta, /, \\, \" ve $ kullanılamaz");
        }
        let mut opts = ClientOptions::parse(uri).run().map_err(mongo_err)?;
        opts.app_name = Some("takipwidget".into());
        opts.connect_timeout = Some(Duration::from_secs(5));
        opts.server_selection_timeout = Some(Duration::from_secs(5));
        let name = database_name(&cfg.database, opts.default_database.as_deref());
        let db = Client::with_options(opts).map_err(mongo_err)?.database(&name);
        db.run_command(doc! { "ping": 1 }).run().map_err(mongo_err)?;
        Ok(Self { db, user_id: crate::pg::workspace_id(workspace) })
    }

    fn coll(&self, t: &str) -> Result<Collection<Document>> {
        Ok(self.db.collection(table(t)?.0))
    }

    /// Koleksiyonu ya da benzersiz indeksi olmayanlar.
    pub fn missing_tables(&self, tables: &[&str]) -> Result<Vec<String>> {
        let existing = self.db.list_collection_names().run().map_err(mongo_err)?;
        let mut missing = vec![];
        for t in tables {
            let ready = existing.iter().any(|c| c == t) && self.coll(t)?.list_index_names().run().map_err(mongo_err)?.iter().any(|i| i == KEY_INDEX);
            if !ready {
                missing.push(t.to_string());
            }
        }
        Ok(missing)
    }

    /// Koleksiyonları ve indeksleri oluşturur (tekrar çalıştırılabilir).
    pub fn install_schema(&self) -> Result<()> {
        let index = |keys: Document, name: &str, unique: bool| {
            IndexModel::builder().keys(keys).options(IndexOptions::builder().name(name.to_string()).unique(unique).build()).build()
        };
        for (t, keys) in TABLES {
            let c = self.coll(t)?;
            let mut key = doc! { "user_id": 1 };
            for k in *keys {
                key.insert(*k, 1);
            }
            c.create_index(index(key, KEY_INDEX, true)).run().map_err(mongo_err)?;
            if *t == "handoffs" || *t == "commands" {
                for (name, field) in [("takip_to", "to_device_id"), ("takip_from", "from_device_id")] {
                    let mut k = doc! { "user_id": 1 };
                    k.insert(field, 1);
                    k.insert("status", 1);
                    c.create_index(index(k, name, false)).run().map_err(mongo_err)?;
                }
            }
        }
        Ok(())
    }

    /// Satırları ekler; `conflict` verilirse o alanlara göre upsert eder.
    pub fn insert(&self, t: &str, rows: &[Value], conflict: Option<&[&str]>) -> Result<()> {
        let c = self.coll(t)?;
        if rows.is_empty() {
            return Ok(());
        }
        match conflict {
            Some(keys) => {
                let cmd = upsert_command(c.name(), &self.user_id, rows, keys)?;
                write_errors(&self.db.run_command(cmd).run().map_err(mongo_err)?)
            }
            None => {
                for row in rows {
                    let mut d = with_defaults(t, to_doc(row)?, DateTime::now());
                    d.insert("user_id", self.user_id.as_str());
                    c.insert_one(d).run().map_err(mongo_err)?;
                }
                Ok(())
            }
        }
    }

    pub fn delete_stale(&self, t: &str, device: &str, before: &str) -> Result<()> {
        let before = DateTime::parse_rfc3339_str(before).map_err(|e| anyhow!("geçersiz zaman: {e}"))?;
        self.coll(t)?
            .delete_many(doc! { "user_id": &self.user_id, "device_id": device, "synced_at": { "$lt": before } })
            .run()
            .map_err(mongo_err)?;
        Ok(())
    }

    /// Çalışma alanının tüm satırları (isteğe bağlı ek süzgeç, sıralama ve sınır).
    pub fn select(&self, t: &str, extra: Document, sort: Document, limit: Option<i64>) -> Result<Vec<Value>> {
        let mut filter = extra;
        filter.insert("user_id", self.user_id.as_str());
        let c = self.coll(t)?;
        let mut find = c.find(filter).projection(doc! { "_id": 0, "user_id": 0 }).sort(sort);
        if let Some(n) = limit {
            find = find.limit(n);
        }
        find.run().map_err(mongo_err)?.map(|d| Ok(to_json(Bson::Document(d.map_err(mongo_err)?)))).collect()
    }

    pub fn update(&self, t: &str, id: &str, patch: &Value) -> Result<()> {
        let set = to_doc(patch)?;
        self.coll(t)?.update_one(doc! { "user_id": &self.user_id, "id": id }, doc! { "$set": set }).run().map_err(mongo_err)?;
        Ok(())
    }

    /// Cihaz silinirken ona bağlı kayıtlar da silinir (Postgres'te `on delete cascade`).
    pub fn delete(&self, t: &str, id: &str) -> Result<()> {
        let c = self.coll(t)?;
        if c.name() == "devices" {
            for child in ["usage_snapshots", "sessions"] {
                self.coll(child)?.delete_many(doc! { "user_id": &self.user_id, "device_id": id }).run().map_err(mongo_err)?;
            }
            for child in ["handoffs", "commands"] {
                self.coll(child)?
                    .delete_many(doc! { "user_id": &self.user_id, "$or": [ { "from_device_id": id }, { "to_device_id": id } ] })
                    .run()
                    .map_err(mongo_err)?;
            }
        }
        c.delete_one(doc! { "user_id": &self.user_id, "id": id }).run().map_err(mongo_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn converts_times_to_bson_dates_and_back() {
        let row = json!({ "id": "a", "last_seen": "2026-01-02T03:04:05.678Z", "resets_at": null,
            "title": "2026-01-02T03:04:05Z", "used_percent": 41.5, "tokens_used": 7, "active": true,
            "profiles": [{ "id": "claude", "available": false }] });
        let d = to_doc(&row).unwrap();
        assert!(matches!(d.get("last_seen"), Some(Bson::DateTime(_))));
        // Zaman alanı olmayan metin, tarihe benzese de metin kalır.
        assert!(matches!(d.get("title"), Some(Bson::String(_))));
        assert_eq!(to_json(Bson::Document(d)), row);
    }

    #[test]
    fn upsert_filters_by_workspace_and_conflict_columns() {
        let rows = [json!({ "device_id": "d", "provider": "codex", "session_id": "s", "user_id": "başkası", "title": "$x" })];
        let cmd = upsert_command("sessions", "u", &rows, &["device_id", "provider", "session_id"]).unwrap();
        let up = cmd.get_array("updates").unwrap()[0].as_document().unwrap();
        assert_eq!(up.get_document("q").unwrap(), &doc! { "user_id": "u", "device_id": "d", "provider": "codex", "session_id": "s" });
        let set = up.get_document("u").unwrap().get_document("$set").unwrap();
        assert_eq!(set.get_str("user_id").unwrap(), "u");
        assert!(up.get_bool("upsert").unwrap());
        assert!(upsert_command("sessions", "u", &rows, &["window_key"]).is_err());
    }

    #[test]
    fn inserts_get_postgres_like_defaults() {
        let now = DateTime::from_millis(1000);
        let d = with_defaults("handoffs", doc! { "status": "pending" }, now);
        assert!(d.get_str("id").unwrap().len() == 36 && *d.get_datetime("created_at").unwrap() == now);
        let d = with_defaults("commands", doc! { "id": "c" }, now);
        assert_eq!(d.get_str("id").unwrap(), "c");
        assert!(!with_defaults("sessions", Document::new(), now).contains_key("id"));
    }

    #[test]
    fn write_errors_in_reply_are_failures() {
        assert!(write_errors(&doc! { "ok": 1, "n": 2 }).is_ok());
        let e = write_errors(&doc! { "ok": 1, "writeErrors": [ { "code": 11000, "errmsg": "duplicate key" } ] }).unwrap_err();
        assert_eq!(e.downcast_ref::<DbFailure>().unwrap().code.as_deref(), Some("11000"));
    }

    #[test]
    fn database_name_falls_back() {
        assert_eq!(database_name(" a ", Some("b")), "a");
        assert_eq!(database_name("", Some("b")), "b");
        assert_eq!(database_name("", None), "takip");
    }

    /// Gerçek sunucuyla: `TAKIP_TEST_MONGO_URI=mongodb://127.0.0.1:27017`. Geçici veritabanı silinir.
    #[test]
    fn real_mongo_round_trip_when_configured() {
        let Ok(uri) = std::env::var("TAKIP_TEST_MONGO_URI") else { return };
        let cfg = MongoSettings { uri, database: format!("takip_test_{}", uuid::Uuid::new_v4().simple()) };
        let m = Mongo::connect(&cfg, "test").unwrap();
        assert_eq!(m.missing_tables(crate::synccheck::TABLES).unwrap().len(), 5);
        m.install_schema().unwrap();
        m.install_schema().unwrap();
        assert!(m.missing_tables(crate::synccheck::TABLES).unwrap().is_empty());
        let now = "2026-01-02T00:00:00.000Z";
        let dev = json!({ "id": "d", "user_id": m.user_id, "name": "n", "last_seen": now });
        for _ in 0..2 {
            m.insert("devices", std::slice::from_ref(&dev), Some(&["id"])).unwrap();
        }
        assert_eq!(m.select("devices", Document::new(), doc! { "last_seen": -1 }, None).unwrap().len(), 1);
        m.insert("sessions", &[json!({ "device_id": "d", "provider": "p", "session_id": "s", "synced_at": now })], Some(&["device_id", "provider", "session_id"])).unwrap();
        m.delete_stale("sessions", "d", "2026-01-03T00:00:00.000Z").unwrap();
        assert!(m.select("sessions", Document::new(), doc! { "_id": 1 }, Some(5)).unwrap().is_empty());
        m.insert("commands", &[json!({ "id": "c", "from_device_id": "d", "to_device_id": "d", "status": "pending" })], None).unwrap();
        assert_eq!(m.select("commands", commands_for_me("d"), doc! { "created_at": 1 }, None).unwrap().len(), 1);
        m.update("commands", "c", &json!({ "status": "done" })).unwrap();
        assert_eq!(m.select("commands", my_command_results("d"), doc! { "created_at": 1 }, None).unwrap().len(), 1);
        m.delete("devices", "d").unwrap();
        assert!(m.select("commands", Document::new(), doc! { "_id": 1 }, None).unwrap().is_empty());
        m.db.drop().run().unwrap();
    }
}
