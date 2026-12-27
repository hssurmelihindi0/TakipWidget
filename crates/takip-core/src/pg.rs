//! Doğrudan Postgres senkron arka ucu (ör. şirket ağında Docker: `server/postgres`).
//!
//! Satırlar Supabase arka ucundakiyle aynı JSON biçiminde okunur/yazılır:
//! yazarken `jsonb_populate_record`, okurken `to_jsonb` kullanılır. Her sorgu çalışma alanı
//! kimliğine (`user_id`) göre süzülür.

use anyhow::{anyhow, bail, Result};
use postgres::{Client, NoTls};
use serde_json::Value;
use std::sync::Mutex;

pub struct Pg {
    db: Mutex<Client>,
    pub user_id: String,
}

/// Çalışma alanı adından sabit kimlik (tüm cihazlarda aynı ad → aynı kimlik).
pub fn workspace_id(workspace: &str) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, format!("takipwidget:{}", workspace.trim().to_lowercase()).as_bytes()).to_string()
}

fn ident(s: &str) -> Result<&str> {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
        Ok(s)
    } else {
        bail!("geçersiz alan adı: {s}")
    }
}

const TABLES: &[&str] = &["devices", "usage_snapshots", "sessions", "handoffs", "commands"];

fn table(t: &str) -> Result<&str> {
    TABLES.iter().find(|x| **x == t).copied().ok_or_else(|| anyhow!("bilinmeyen tablo {t}"))
}

fn pg_err(e: postgres::Error) -> anyhow::Error {
    let (code, message) = match e.as_db_error() {
        Some(d) => (Some(d.code().code().to_string()), format!("Postgres: {}", d.message())),
        None => {
            let cause = std::error::Error::source(&e).map(|c| format!(": {c}")).unwrap_or_default();
            (None, format!("Postgres'e bağlanılamadı: {e}{cause}"))
        }
    };
    crate::synccheck::DbFailure { code, message }.into()
}

impl Pg {
    pub fn connect(url: &str, workspace: &str) -> Result<Self> {
        let url = url.trim();
        if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
            bail!("adres postgres://kullanici:parola@sunucu:5432/veritabani biçiminde olmalı");
        }
        if workspace.trim().is_empty() {
            bail!("çalışma alanı adı boş olamaz");
        }
        if url.contains("sslmode=require") || url.contains("sslmode=verify") {
            bail!("TLS bağlantısı henüz desteklenmiyor; yerel ağda sslmode olmadan bağlanın");
        }
        let mut cfg: postgres::Config = url.parse().map_err(|e| anyhow!("adres çözümlenemedi: {e}"))?;
        cfg.connect_timeout(std::time::Duration::from_secs(5));
        cfg.application_name("takipwidget");
        let db = cfg.connect(NoTls).map_err(pg_err)?;
        Ok(Self { db: Mutex::new(db), user_id: workspace_id(workspace) })
    }

    /// Verilen tablolardan veritabanında olmayanlar.
    pub fn missing_tables(&self, tables: &[&str]) -> Result<Vec<String>> {
        let mut db = self.db.lock().unwrap();
        let mut missing = vec![];
        for t in tables {
            let name = format!("public.{}", table(t)?);
            let row = db.query_one("select to_regclass($1::text) is not null", &[&name]).map_err(pg_err)?;
            if !row.get::<_, bool>(0) {
                missing.push(t.to_string());
            }
        }
        Ok(missing)
    }

    /// `server/postgres/init.sql` (tekrar çalıştırılabilir; tek işlem olarak yürür).
    pub fn install_schema(&self) -> Result<()> {
        self.db.lock().unwrap().batch_execute(include_str!("../../../server/postgres/init.sql")).map_err(pg_err)
    }

    fn rows(&self, sql: &str, params: &[&(dyn postgres::types::ToSql + Sync)]) -> Result<Vec<Value>> {
        let mut db = self.db.lock().unwrap();
        let row = db.query_one(&format!("select coalesce(jsonb_agg(x), '[]'::jsonb) from ({sql}) x"), params).map_err(pg_err)?;
        let v: Value = row.get(0);
        Ok(v.as_array().cloned().unwrap_or_default())
    }

    /// Satırları ekler; `conflict` verilirse çakışmada günceller.
    pub fn insert(&self, t: &str, rows: &[Value], conflict: Option<&[&str]>) -> Result<()> {
        let t = table(t)?;
        let Some(first) = rows.first() else { return Ok(()) };
        let cols: Vec<&str> = first.as_object().ok_or_else(|| anyhow!("satır nesne değil"))?.keys().map(|k| ident(k)).collect::<Result<_>>()?;
        let list = cols.join(",");
        let mut sql = format!("insert into public.{t} ({list}) select {list} from jsonb_populate_recordset(null::public.{t}, $1::text::jsonb)");
        if let Some(c) = conflict {
            let upd: Vec<String> = cols.iter().filter(|x| !c.contains(x)).map(|x| format!("{x}=excluded.{x}")).collect();
            sql += &format!(" on conflict ({}) do update set {}", c.join(","), upd.join(","));
        }
        let body = Value::Array(rows.to_vec()).to_string();
        self.db.lock().unwrap().execute(&sql, &[&body]).map_err(pg_err)?;
        Ok(())
    }

    pub fn delete_stale(&self, t: &str, device: &str, before: &str) -> Result<()> {
        let t = table(t)?;
        self.db
            .lock()
            .unwrap()
            .execute(
                &format!("delete from public.{t} where user_id=$1::text::uuid and device_id=$2::text::uuid and synced_at < $3::text::timestamptz"),
                &[&self.user_id, &device, &before],
            )
            .map_err(pg_err)?;
        Ok(())
    }

    /// Çalışma alanının tüm satırları (isteğe bağlı ek koşulla).
    pub fn select(&self, t: &str, extra_where: &str, order: &str, params: &[&str]) -> Result<Vec<Value>> {
        let t = table(t)?;
        let mut p: Vec<&(dyn postgres::types::ToSql + Sync)> = vec![&self.user_id];
        for x in params {
            p.push(x);
        }
        let w = if extra_where.is_empty() { String::new() } else { format!(" and ({extra_where})") };
        self.rows(&format!("select to_jsonb(r) - 'user_id' as j from public.{t} r where user_id=$1::text::uuid{w} order by {order}"), &p)
            .map(|v| v.into_iter().map(|x| x["j"].clone()).collect())
    }

    pub fn update(&self, t: &str, id: &str, patch: &Value) -> Result<()> {
        let t = table(t)?;
        let cols: Vec<&str> = patch.as_object().ok_or_else(|| anyhow!("güncelleme nesne değil"))?.keys().map(|k| ident(k)).collect::<Result<_>>()?;
        let list = cols.join(",");
        let sql = format!(
            "update public.{t} set ({list}) = (select {list} from jsonb_populate_record(null::public.{t}, $1::text::jsonb)) where id=$2::text::uuid and user_id=$3::text::uuid"
        );
        self.db.lock().unwrap().execute(&sql, &[&patch.to_string(), &id, &self.user_id]).map_err(pg_err)?;
        Ok(())
    }

    pub fn delete(&self, t: &str, id: &str) -> Result<()> {
        let t = table(t)?;
        self.db
            .lock()
            .unwrap()
            .execute(&format!("delete from public.{t} where id=$1::text::uuid and user_id=$2::text::uuid"), &[&id, &self.user_id])
            .map_err(pg_err)?;
        Ok(())
    }
}
