//! Doğrudan Microsoft SQL Server senkron arka ucu (şema: `server/mssql/schema.sql`).
//!
//! Satırlar diğer arka uçlardaki JSON biçimiyle taşınır: yazarken `OPENJSON ... WITH`, okurken
//! `FOR JSON PATH` kullanılır. Her sorgu çalışma alanı kimliğine (`user_id`) göre süzülür.
//! SQL Server 2016 ve üstü gerekir (veritabanı uyumluluk düzeyi en az 130).

use crate::settings::MssqlSettings;
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;
use std::sync::Mutex;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, ToSql};
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
/// Anahtar sütunları Postgres gibi büyük/küçük harfe duyarlı karşılaştırılır.
const BIN: &str = "Latin1_General_100_BIN2";

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Uuid,
    Text,
    /// Anahtar / dizin sütunu (sınırlı uzunluk).
    Key(u16),
    Time,
    Bool,
    Real,
    Big,
    Json,
}

impl Ty {
    fn sql(self) -> String {
        match self {
            Ty::Uuid => "uniqueidentifier".into(),
            Ty::Text | Ty::Json => "nvarchar(max)".into(),
            Ty::Key(n) => format!("nvarchar({n})"),
            Ty::Time => "datetimeoffset(7)".into(),
            Ty::Bool => "bit".into(),
            Ty::Real => "real".into(),
            Ty::Big => "bigint".into(),
        }
    }
}

type Columns = &'static [(&'static str, Ty)];

const DEVICES: Columns = &[
    ("id", Ty::Uuid),
    ("user_id", Ty::Uuid),
    ("name", Ty::Text),
    ("os", Ty::Text),
    ("app_version", Ty::Text),
    ("last_seen", Ty::Time),
    ("profiles", Ty::Json),
];
const USAGE: Columns = &[
    ("device_id", Ty::Uuid),
    ("user_id", Ty::Uuid),
    ("window_key", Ty::Key(440)),
    ("provider", Ty::Text),
    ("profile", Ty::Text),
    ("account", Ty::Text),
    ("kind", Ty::Text),
    ("label", Ty::Text),
    ("used_percent", Ty::Real),
    ("tokens_used", Ty::Big),
    ("resets_at", Ty::Time),
    ("source", Ty::Text),
    ("observed_at", Ty::Time),
    ("synced_at", Ty::Time),
];
const SESSIONS: Columns = &[
    ("device_id", Ty::Uuid),
    ("user_id", Ty::Uuid),
    ("provider", Ty::Key(64)),
    ("profile", Ty::Text),
    ("session_id", Ty::Key(300)),
    ("title", Ty::Text),
    ("cwd", Ty::Text),
    ("origin", Ty::Text),
    ("model", Ty::Text),
    ("active", Ty::Bool),
    ("last_activity", Ty::Time),
    ("synced_at", Ty::Time),
];
const HANDOFFS: Columns = &[
    ("id", Ty::Uuid),
    ("user_id", Ty::Uuid),
    ("from_device_id", Ty::Uuid),
    ("to_device_id", Ty::Uuid),
    ("from_provider", Ty::Text),
    ("from_profile", Ty::Text),
    ("session_id", Ty::Text),
    ("session_title", Ty::Text),
    ("to_profile", Ty::Text),
    ("cwd", Ty::Text),
    ("status", Ty::Key(16)),
    ("package", Ty::Text),
    ("error", Ty::Text),
    ("created_at", Ty::Time),
    ("updated_at", Ty::Time),
];
const COMMANDS: Columns = &[
    ("id", Ty::Uuid),
    ("user_id", Ty::Uuid),
    ("from_device_id", Ty::Uuid),
    ("to_device_id", Ty::Uuid),
    ("provider", Ty::Text),
    ("profile", Ty::Text),
    ("session_id", Ty::Text),
    ("cwd", Ty::Text),
    ("kind", Ty::Text),
    ("allow_edits", Ty::Bool),
    ("payload", Ty::Text),
    ("status", Ty::Key(16)),
    ("result", Ty::Text),
    ("error", Ty::Text),
    ("created_at", Ty::Time),
    ("updated_at", Ty::Time),
];

const TABLES: &[(&str, Columns)] =
    &[("devices", DEVICES), ("usage_snapshots", USAGE), ("sessions", SESSIONS), ("handoffs", HANDOFFS), ("commands", COMMANDS)];

fn table(t: &str) -> Result<(&'static str, Columns)> {
    TABLES.iter().find(|x| x.0 == t).copied().ok_or_else(|| anyhow!("bilinmeyen tablo {t}"))
}

/// Satırdaki alanları tablonun sütunlarıyla eşler (bilinmeyen ad SQL'e giremez).
fn row_columns(cols: Columns, row: &Value) -> Result<Vec<(&'static str, Ty)>> {
    row.as_object()
        .ok_or_else(|| anyhow!("satır nesne değil"))?
        .keys()
        .map(|k| cols.iter().find(|c| c.0 == k).copied().ok_or_else(|| anyhow!("geçersiz alan adı: {k}")))
        .collect()
}

fn openjson(cols: &[(&str, Ty)]) -> String {
    let with: Vec<String> = cols
        .iter()
        .map(|(n, t)| format!("[{n}] {} '$.{n}'{}", t.sql(), if *t == Ty::Json { " as json" } else { "" }))
        .collect();
    format!("openjson(@P1) with ({})", with.join(", "))
}

fn names(cols: &[(&str, Ty)], prefix: &str) -> String {
    cols.iter().map(|(n, _)| format!("{prefix}[{n}]")).collect::<Vec<_>>().join(", ")
}

fn insert_sql(t: &str, cols: &[(&str, Ty)]) -> String {
    format!("insert into dbo.[{t}] ({}) select {} from {}", names(cols, ""), names(cols, ""), openjson(cols))
}

/// Çakışmada güncelle, yoksa ekle. MERGE yerine kilitli update + insert.
fn upsert_sql(t: &str, cols: &[(&str, Ty)], conflict: &[&str]) -> Result<String> {
    let on = conflict
        .iter()
        .map(|k| {
            let (n, ty) = cols.iter().find(|c| c.0 == *k).ok_or_else(|| anyhow!("çakışma alanı satırda yok: {k}"))?;
            let collate = if matches!(ty, Ty::Key(_)) { format!(" collate {BIN}") } else { String::new() };
            Ok(format!("t.[{n}] = s.[{n}]{collate}"))
        })
        .collect::<Result<Vec<_>>>()?
        .join(" and ");
    let set = cols.iter().filter(|c| !conflict.contains(&c.0)).map(|(n, _)| format!("t.[{n}] = s.[{n}]")).collect::<Vec<_>>().join(", ");
    let src = openjson(cols);
    Ok(format!(
        "set xact_abort on; begin tran; \
         update t set {set} from dbo.[{t}] t with (updlock, serializable) join {src} s on {on}; \
         insert into dbo.[{t}] ({}) select {} from {src} s where not exists (select 1 from dbo.[{t}] t with (updlock, serializable) where {on}); \
         commit;",
        names(cols, ""),
        names(cols, "s."),
    ))
}

/// Tek JSON dizisi döndüren sorgu. `user_id` dışarı verilmez.
fn select_sql(t: &str, cols: Columns, extra_where: &str, order: &str, top: Option<u32>) -> String {
    let list: Vec<String> = cols
        .iter()
        .filter(|c| c.0 != "user_id")
        .map(|(n, ty)| match ty {
            // SQL Server kimlikleri büyük harfle yazar; uygulama küçük harf bekler.
            Ty::Uuid => format!("lower(convert(nvarchar(36), [{n}])) as [{n}]"),
            Ty::Json => format!("json_query([{n}]) as [{n}]"),
            _ => format!("[{n}]"),
        })
        .collect();
    let top = top.map(|n| format!("top ({n}) ")).unwrap_or_default();
    let w = if extra_where.is_empty() { String::new() } else { format!(" and ({extra_where})") };
    let order = if order.is_empty() { String::new() } else { format!(" order by {order}") };
    format!(
        "select (select {top}{} from dbo.[{t}] where user_id = @P1{w}{order} for json path, include_null_values) as j",
        list.join(", ")
    )
}

/// JSON satırını SQL Server'ın okuyabileceği hale getirir: datetimeoffset en fazla 7 ondalık basamak
/// kabul eder, chrono ise 9 basamak (nanosaniye) yazabilir.
fn prepare_row(cols: &[(&str, Ty)], row: &Value) -> Value {
    let mut row = row.clone();
    for (n, _) in cols.iter().filter(|c| c.1 == Ty::Time) {
        if let Some(d) = row[*n].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
            row[*n] = Value::String(d.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Micros, false));
        }
    }
    row
}

fn parse_rows(j: Option<&str>) -> Result<Vec<Value>> {
    Ok(match j {
        Some(s) => serde_json::from_str(s)?,
        None => vec![],
    })
}

fn has_key(connection_string: &str, key: &str) -> bool {
    connection_string.split(';').any(|p| p.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(key)))
}

fn config(s: &MssqlSettings) -> Result<Config> {
    let cs = s.connection_string.trim();
    let mut cfg = if cs.is_empty() {
        let server = s.server.trim();
        if server.is_empty() || s.database.trim().is_empty() {
            bail!("sunucu ve veritabanı adı gerekli");
        }
        if server.contains('\\') {
            bail!("adlandırılmış örnek (sunucu\\örnek) desteklenmiyor; sunucu adı ve TCP portunu yazın");
        }
        let mut cfg = Config::new();
        cfg.host(server);
        cfg.port(if s.port == 0 { 1433 } else { s.port });
        cfg.database(s.database.trim());
        if !s.user.trim().is_empty() {
            cfg.authentication(AuthMethod::sql_server(s.user.trim(), &s.password));
        } else {
            #[cfg(windows)]
            cfg.authentication(AuthMethod::Integrated);
            #[cfg(not(windows))]
            bail!("kullanıcı adı ve parola gerekli");
        }
        cfg
    } else {
        // Hata metni bağlantı dizesini (parolayı) içerebileceği için aktarılmaz.
        let mut cfg = Config::from_ado_string(cs).map_err(|_| anyhow!("bağlantı dizesi çözümlenemedi"))?;
        // tiberius, `Encrypt` yazılmamışsa yalnızca girişi şifreler; varsayılanımız her şeyi şifrelemek.
        if !has_key(cs, "encrypt") {
            cfg.encryption(EncryptionLevel::Required);
        }
        cfg
    };
    // Sertifika dosyası verilmişken `trust_cert` çağırmak tiberius'ta panik yapar.
    if s.trust_server_certificate && !has_key(cs, "trustservercertificateca") {
        cfg.trust_cert();
    }
    cfg.application_name("takipwidget");
    Ok(cfg)
}

fn failure(code: Option<String>, message: String) -> anyhow::Error {
    crate::synccheck::DbFailure { code, message }.into()
}

fn db_err(e: tiberius::error::Error) -> anyhow::Error {
    match e {
        tiberius::error::Error::Server(t) => failure(Some(t.code().to_string()), format!("SQL Server: {}", t.message())),
        e => failure(None, format!("SQL Server'a bağlanılamadı: {e}")),
    }
}

pub struct Mssql {
    rt: Runtime,
    db: Mutex<Client<Compat<TcpStream>>>,
    pub user_id: String,
}

impl Mssql {
    pub fn connect(s: &MssqlSettings, workspace: &str) -> Result<Self> {
        if workspace.trim().is_empty() {
            bail!("çalışma alanı adı boş olamaz");
        }
        let cfg = config(s)?;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let db = rt.block_on(async {
            tokio::time::timeout(CONNECT_TIMEOUT, async {
                let tcp = TcpStream::connect(cfg.get_addr()).await.map_err(|e| failure(None, format!("SQL Server'a bağlanılamadı: {e}")))?;
                tcp.set_nodelay(true)?;
                Client::connect(cfg, tcp.compat_write()).await.map_err(db_err)
            })
            .await
            .map_err(|_| failure(None, "SQL Server'a bağlanılamadı: zaman aşımı".into()))?
        })?;
        Ok(Self { rt, db: Mutex::new(db), user_id: crate::pg::workspace_id(workspace) })
    }

    fn execute(&self, sql: &str, params: &[&dyn ToSql]) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        self.rt.block_on(async {
            tokio::time::timeout(QUERY_TIMEOUT, db.execute(sql, params))
                .await
                .map_err(|_| anyhow!("SQL Server: sorgu zaman aşımı"))?
                .map_err(db_err)?;
            Ok(())
        })
    }

    /// Verilen tablolardan veritabanında olmayanlar.
    pub fn missing_tables(&self, tables: &[&str]) -> Result<Vec<String>> {
        let mut missing = vec![];
        for t in tables {
            let name = format!("dbo.{}", table(t)?.0);
            let mut db = self.db.lock().unwrap();
            let found = self.rt.block_on(async {
                let row = tokio::time::timeout(QUERY_TIMEOUT, async {
                    db.query("select cast(case when object_id(@P1, N'U') is null then 0 else 1 end as bit)", &[&name.as_str()])
                        .await?
                        .into_row()
                        .await
                })
                .await
                .map_err(|_| anyhow!("SQL Server: sorgu zaman aşımı"))?
                .map_err(db_err)?;
                Ok::<_, anyhow::Error>(row.and_then(|r| r.get::<bool, _>(0)).unwrap_or(false))
            })?;
            if !found {
                missing.push(t.to_string());
            }
        }
        Ok(missing)
    }

    /// `server/mssql/schema.sql` (tekrar çalıştırılabilir), tek işlem olarak.
    pub fn install_schema(&self) -> Result<()> {
        let sql = format!("set xact_abort on; begin tran;\n{}\ncommit;", include_str!("../../../server/mssql/schema.sql"));
        let mut db = self.db.lock().unwrap();
        self.rt.block_on(async {
            tokio::time::timeout(QUERY_TIMEOUT, async { db.simple_query(sql).await?.into_results().await })
                .await
                .map_err(|_| anyhow!("SQL Server: sorgu zaman aşımı"))?
                .map_err(db_err)?;
            Ok(())
        })
    }

    /// Satırları ekler; `conflict` verilirse çakışmada günceller.
    pub fn insert(&self, t: &str, rows: &[Value], conflict: Option<&[&str]>) -> Result<()> {
        let (t, all) = table(t)?;
        let Some(first) = rows.first() else { return Ok(()) };
        let cols = row_columns(all, first)?;
        let sql = match conflict {
            Some(c) => upsert_sql(t, &cols, c)?,
            None => insert_sql(t, &cols),
        };
        let body = Value::Array(rows.iter().map(|r| prepare_row(&cols, r)).collect()).to_string();
        self.execute(&sql, &[&body.as_str()])
    }

    pub fn delete_stale(&self, t: &str, device: &str, before: &str) -> Result<()> {
        let (t, _) = table(t)?;
        self.execute(
            &format!("delete from dbo.[{t}] where user_id = @P1 and device_id = @P2 and synced_at < convert(datetimeoffset(7), @P3)"),
            &[&self.user_id.as_str(), &device, &before],
        )
    }

    /// Çalışma alanının tüm satırları (isteğe bağlı ek koşulla; parametreler @P2'den başlar).
    pub fn select(&self, t: &str, extra_where: &str, order: &str, top: Option<u32>, params: &[&str]) -> Result<Vec<Value>> {
        let (t, cols) = table(t)?;
        let sql = select_sql(t, cols, extra_where, order, top);
        let user = self.user_id.as_str();
        let mut p: Vec<&dyn ToSql> = vec![&user];
        p.extend(params.iter().map(|x| x as &dyn ToSql));
        let mut db = self.db.lock().unwrap();
        self.rt.block_on(async {
            let row = tokio::time::timeout(QUERY_TIMEOUT, async { db.query(sql.as_str(), &p).await?.into_row().await })
                .await
                .map_err(|_| anyhow!("SQL Server: sorgu zaman aşımı"))?
                .map_err(db_err)?;
            match row {
                Some(r) => parse_rows(r.try_get::<&str, _>(0).map_err(db_err)?),
                None => Ok(vec![]),
            }
        })
    }

    pub fn update(&self, t: &str, id: &str, patch: &Value) -> Result<()> {
        let (t, all) = table(t)?;
        let cols = row_columns(all, patch)?;
        let set = cols.iter().map(|(n, _)| format!("t.[{n}] = s.[{n}]")).collect::<Vec<_>>().join(", ");
        let sql = format!(
            "update t set {set} from dbo.[{t}] t cross join {} s where t.id = @P2 and t.user_id = @P3",
            openjson(&cols)
        );
        let body = prepare_row(&cols, patch).to_string();
        self.execute(&sql, &[&body.as_str(), &id, &self.user_id.as_str()])
    }

    pub fn delete(&self, t: &str, id: &str) -> Result<()> {
        let (t, _) = table(t)?;
        let own = format!("delete from dbo.[{t}] where id = @P1 and user_id = @P2");
        let sql = if t == "devices" {
            // SQL Server aynı tabloya iki basamaklı silmeye izin vermez; hedefi bu cihaz olanlar elle silinir.
            format!(
                "set xact_abort on; begin tran; \
                 delete from dbo.handoffs where to_device_id = @P1 and user_id = @P2; \
                 delete from dbo.commands where to_device_id = @P1 and user_id = @P2; \
                 {own}; commit;"
            )
        } else {
            own
        };
        self.execute(&sql, &[&id, &self.user_id.as_str()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mssql_sql_uretimi() {
        let (t, all) = table("sessions").unwrap();
        let row = json!({"device_id": "d", "user_id": "u", "provider": "p", "session_id": "s", "title": "x"});
        let cols = row_columns(all, &row).unwrap();
        let sql = upsert_sql(t, &cols, &["device_id", "provider", "session_id"]).unwrap();
        assert!(sql.contains("[session_id] nvarchar(300) '$.session_id'"));
        assert!(sql.contains("t.[session_id] = s.[session_id] collate Latin1_General_100_BIN2"));
        assert!(sql.contains("set t.[title] = s.[title], t.[user_id] = s.[user_id] from"));
        assert!(row_columns(all, &json!({"x]; drop table devices;--": 1})).is_err());

        let sql = select_sql("devices", DEVICES, "", "last_seen desc", Some(5));
        assert!(sql.starts_with("select (select top (5) lower(convert(nvarchar(36), [id])) as [id], "));
        assert!(sql.contains("json_query([profiles]) as [profiles]"));
        assert!(sql.contains("where user_id = @P1 order by last_seen desc for json path, include_null_values) as j"));
        assert!(!sql.contains("[user_id]"));
    }

    #[test]
    fn mssql_satir_donusumu() {
        let cols = [("updated_at", Ty::Time), ("error", Ty::Text)];
        let out = prepare_row(&cols, &json!({"updated_at": "2026-01-02T03:04:05.123456789Z", "error": null}));
        assert_eq!(out, json!({"updated_at": "2026-01-02T03:04:05.123456+00:00", "error": null}));
        assert!(parse_rows(None).unwrap().is_empty());
        assert_eq!(parse_rows(Some(r#"[{"active":true}]"#)).unwrap()[0]["active"], true);
    }

    #[test]
    fn mssql_baglanti_ayari() {
        let mut s = MssqlSettings { server: "db".into(), database: "takip".into(), user: "u".into(), ..Default::default() };
        assert_eq!(config(&s).unwrap().get_addr(), "db:1433");
        s.connection_string = "Server=tcp:other,14330;Database=takip;User Id=u;Password=p".into();
        assert_eq!(config(&s).unwrap().get_addr(), "other:14330");
        assert!(!has_key(&s.connection_string, "encrypt"));
        assert!(has_key("Server=x; Encrypt = false", "encrypt"));
    }

    /// Rust sütun listesi ile `schema.sql` aynı kalmalı.
    #[test]
    fn mssql_sema_uyumu() {
        let schema = include_str!("../../../server/mssql/schema.sql");
        for (t, cols) in TABLES {
            let body = schema.split(&format!("create table dbo.{t} (")).nth(1).unwrap().split("\n);").next().unwrap();
            for (n, ty) in *cols {
                let line = body.lines().find(|l| l.split_whitespace().next() == Some(n)).unwrap_or_else(|| panic!("{t}.{n} yok"));
                assert!(line.split_whitespace().nth(1).unwrap().trim_end_matches(',') == ty.sql(), "{t}.{n}: {line}");
            }
        }
    }
}
