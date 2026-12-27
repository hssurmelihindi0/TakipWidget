//! Senkron ayarını kaydetmeden deneme ("Bağlantıyı dene") ve kendi sunucusunda şema kurma.

use crate::settings::{SyncBackend, SyncSettings};
use serde::Serialize;

/// Senkronun kullandığı tablolar (tüm arka uçlarda aynı; MongoDB'de koleksiyon).
pub const TABLES: &[&str] = &["devices", "usage_snapshots", "sessions", "handoffs", "commands"];

/// Arka uçtan gelen hata. `code`: Postgres SQLSTATE, SQL Server / MongoDB hata numarası, Supabase'de
/// PostgREST kodu ya da HTTP durumu. `None` = sunucudan yanıt alınamadı.
#[derive(Debug)]
pub struct DbFailure {
    pub code: Option<String>,
    pub message: String,
}

impl std::fmt::Display for DbFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DbFailure {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Ok,
    Unreachable,
    Auth,
    Database,
    Permission,
    Tls,
    MissingTables,
    /// Formdaki değerler eksik / hatalı; bağlantı denenmedi.
    Config,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncCheck {
    pub ok: bool,
    pub kind: CheckKind,
    pub message: String,
    pub missing: Vec<String>,
}

/// Sunucu hatasının türü.
pub fn classify(backend: SyncBackend, code: Option<&str>, text: &str) -> CheckKind {
    use CheckKind::*;
    let t = text.to_lowercase();
    let Some(code) = code else {
        return if t.contains("password missing") || t.contains("authentication") || t.contains("sspi") {
            Auth
        } else if t.contains("tls") || t.contains("certificate") {
            Tls
        } else {
            Unreachable
        };
    };
    match backend {
        SyncBackend::Postgres => match code {
            "28P01" | "28000" => Auth,
            "3D000" => Database,
            "42501" => Permission,
            "42P01" => MissingTables,
            _ => Error,
        },
        SyncBackend::Mssql => match code {
            "18456" | "18452" => Auth,
            "4060" => Database,
            "229" | "230" | "262" | "916" => Permission,
            "208" => MissingTables,
            _ => Error,
        },
        // 8000: Atlas'ın genel hata kodu ("bad auth" dahil).
        SyncBackend::Mongo => match code {
            "18" => Auth,
            "8000" if t.contains("auth") => Auth,
            "13" => Permission,
            _ => Error,
        },
        SyncBackend::Supabase => match code {
            "PGRST205" | "42P01" => MissingTables,
            // Tablo var ama anonim anahtara kapalı (beklenen kurulum).
            "42501" => Ok,
            "401" | "403" | "PGRST301" | "PGRST302" => Auth,
            "404" => Config,
            _ => Error,
        },
    }
}

fn server_name(b: SyncBackend) -> &'static str {
    match b {
        SyncBackend::Supabase => "Supabase",
        SyncBackend::Postgres => "Postgres",
        SyncBackend::Mssql => "SQL Server",
        SyncBackend::Mongo => "MongoDB",
    }
}

fn result(backend: SyncBackend, kind: CheckKind, missing: Vec<String>, detail: &str) -> SyncCheck {
    use CheckKind::*;
    let name = server_name(backend);
    let mut message = match kind {
        Ok => "Tamam: bağlantı kuruldu, gerekli tablolar yerinde.".to_string(),
        Unreachable => format!("{name} sunucusuna ulaşılamadı. Adresi, portu ve ağı kontrol edin."),
        Auth => match backend {
            SyncBackend::Supabase => "Kimlik doğrulama hatası: anahtar kabul edilmedi.".into(),
            _ => "Kimlik doğrulama hatası: kullanıcı adı ya da parola yanlış.".into(),
        },
        Database => "Sunucuya ulaşıldı ama veritabanı açılamadı. Veritabanı adını kontrol edin.".into(),
        Permission => "Bu kullanıcının veritabanında yetkisi yok.".into(),
        Tls => "Güvenli bağlantı (TLS) kurulamadı. Sertifikayı kontrol edin ya da \"sertifikaya güven\" seçeneğini deneyin.".into(),
        MissingTables if backend == SyncBackend::Mongo => format!("Bağlantı tamam ama koleksiyon ya da indeks eksik: {}.", missing.join(", ")),
        MissingTables => format!("Bağlantı tamam ama tablolar eksik: {}.", missing.join(", ")),
        Config => match backend {
            SyncBackend::Supabase if !detail.starts_with("Supabase ") => String::new(),
            SyncBackend::Supabase => "Proje adresi yanlış görünüyor (404).".into(),
            _ => String::new(),
        },
        Error => format!("{name} hatası."),
    };
    if message.is_empty() {
        message = format!("Ayar eksik ya da hatalı: {detail}");
    } else if !matches!(kind, Ok | MissingTables | Config) && !detail.is_empty() {
        message = format!("{message} (Ayrıntı: {detail})");
    }
    SyncCheck { ok: kind == Ok, kind, message, missing }
}

/// Bulunamayan tablolara göre sonuç.
pub fn report(backend: SyncBackend, missing: Vec<String>) -> SyncCheck {
    let kind = if missing.is_empty() { CheckKind::Ok } else { CheckKind::MissingTables };
    result(backend, kind, missing, "")
}

fn failure(backend: SyncBackend, e: &anyhow::Error) -> SyncCheck {
    let detail: String = e.to_string().chars().take(200).collect();
    let kind = match e.downcast_ref::<DbFailure>() {
        Some(f) => classify(backend, f.code.as_deref(), &f.message),
        None => CheckKind::Config,
    };
    let missing = if kind == CheckKind::MissingTables { TABLES.iter().map(|t| t.to_string()).collect() } else { vec![] };
    result(backend, kind, missing, &detail)
}

fn missing_tables(cfg: &SyncSettings) -> anyhow::Result<Vec<String>> {
    Ok(match cfg.backend {
        SyncBackend::Postgres => crate::pg::Pg::connect(&cfg.postgres_url, &cfg.workspace)?.missing_tables(TABLES)?,
        SyncBackend::Mssql => crate::mssql::Mssql::connect(&cfg.mssql, &cfg.workspace)?.missing_tables(TABLES)?,
        SyncBackend::Mongo => crate::mongo::Mongo::connect(&cfg.mongo, &cfg.workspace)?.missing_tables(TABLES)?,
        SyncBackend::Supabase => {
            let mut missing = vec![];
            for t in TABLES {
                if let Err(e) = crate::sync::supabase_probe(cfg, t) {
                    match e.downcast_ref::<DbFailure>().map(|f| classify(cfg.backend, f.code.as_deref(), &f.message)) {
                        Some(CheckKind::Ok) => {}
                        Some(CheckKind::MissingTables) => missing.push(t.to_string()),
                        _ => return Err(e),
                    }
                }
            }
            missing
        }
    })
}

/// Bağlanır, basit bir sorgu çalıştırır ve tabloları denetler. Hiçbir şey kaydetmez.
pub fn test(cfg: &SyncSettings) -> SyncCheck {
    match missing_tables(cfg) {
        Ok(m) => report(cfg.backend, m),
        Err(e) => failure(cfg.backend, &e),
    }
}

/// Kendi sunucusunda şemayı (MongoDB'de koleksiyon + indeks; tekrar çalıştırılabilir) kurar, sonra denetler.
pub fn install_schema(cfg: &SyncSettings) -> SyncCheck {
    let run = || -> anyhow::Result<()> {
        match cfg.backend {
            SyncBackend::Postgres => crate::pg::Pg::connect(&cfg.postgres_url, &cfg.workspace)?.install_schema(),
            SyncBackend::Mssql => crate::mssql::Mssql::connect(&cfg.mssql, &cfg.workspace)?.install_schema(),
            SyncBackend::Mongo => crate::mongo::Mongo::connect(&cfg.mongo, &cfg.workspace)?.install_schema(),
            SyncBackend::Supabase => anyhow::bail!("Supabase'de şema SQL Editor'den kurulur (docs/SUPABASE.md)"),
        }
    };
    match run() {
        Ok(()) => test(cfg),
        Err(e) => failure(cfg.backend, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CheckKind::*;
    use SyncBackend::{Mongo, Mssql, Postgres, Supabase};

    #[test]
    fn classifies_server_errors() {
        for (b, code, text, want) in [
            (Postgres, None, "error connecting to server: Connection refused", Unreachable),
            (Postgres, None, "invalid configuration: password missing", Auth),
            (Postgres, None, "error performing TLS handshake", Tls),
            (Postgres, Some("28P01"), "password authentication failed", Auth),
            (Postgres, Some("3D000"), "database does not exist", Database),
            (Postgres, Some("42501"), "permission denied", Permission),
            (Postgres, Some("XX000"), "?", Error),
            (Mssql, None, "zaman aşımı", Unreachable),
            (Mssql, None, "Error forming TLS connection", Tls),
            (Mssql, Some("18456"), "Login failed", Auth),
            (Mssql, Some("4060"), "Cannot open database", Database),
            (Mssql, Some("229"), "denied", Permission),
            (Mongo, None, "Server selection timeout: Connection refused", Unreachable),
            (Mongo, Some("18"), "SCRAM failure", Auth),
            (Mongo, Some("8000"), "bad auth : authentication failed", Auth),
            (Mongo, Some("13"), "not authorized", Permission),
            (Supabase, None, "Dns Failed", Unreachable),
            (Supabase, Some("401"), "Invalid API key", Auth),
            (Supabase, Some("42501"), "permission denied for table", Ok),
            (Supabase, Some("PGRST205"), "Could not find the table", MissingTables),
            (Supabase, Some("404"), "", Config),
        ] {
            assert_eq!(classify(b, code, text), want, "{b:?} {code:?} {text}");
        }
    }

    #[test]
    fn messages_name_missing_tables_and_config_problems() {
        let r = report(Postgres, vec!["sessions".into(), "commands".into()]);
        assert!(!r.ok && r.kind == MissingTables && r.message.contains("sessions, commands"));
        assert!(report(Mssql, vec![]).ok);
        // Bağlantı denenmeden yakalanan form hataları.
        let cfg = SyncSettings { backend: Postgres, postgres_url: "localhost".into(), ..Default::default() };
        let r = test(&cfg);
        assert!(r.kind == Config && r.message.starts_with("Ayar eksik ya da hatalı:"), "{}", r.message);
        let cfg = SyncSettings { backend: Supabase, ..Default::default() };
        assert_eq!(test(&cfg).kind, Config);
        assert_eq!(install_schema(&cfg).kind, Config);
    }

    #[test]
    fn mongo_config_and_unreachable_server() {
        let cfg = |uri: &str| SyncSettings {
            backend: Mongo,
            mongo: crate::settings::MongoSettings { uri: uri.into(), database: String::new() },
            workspace: "test".into(),
            ..Default::default()
        };
        assert_eq!(test(&cfg("localhost:27017")).kind, Config);
        // Kapalı port: gerçek sürücü, sunucu gerekmez.
        let r = test(&cfg("mongodb://127.0.0.1:1"));
        assert_eq!(r.kind, Unreachable, "{}", r.message);
    }

    /// Gerçek Postgres ile: `TAKIP_TEST_PG=postgres://u:p@127.0.0.1:PORT/bos_veritabani`.
    #[test]
    fn real_postgres_when_configured() {
        let Some(url) = std::env::var("TAKIP_TEST_PG").ok() else { return };
        let cfg = |url: &str| SyncSettings { backend: Postgres, postgres_url: url.into(), workspace: "test".into(), ..Default::default() };
        let before = test(&cfg(&url));
        assert_eq!((before.kind, before.missing.len()), (MissingTables, 5), "{}", before.message);
        for _ in 0..2 {
            let r = install_schema(&cfg(&url));
            assert!(r.ok, "{}", r.message);
        }
        assert!(test(&cfg(&url)).ok);
        let after = url.split_once('@').unwrap().1;
        let wrong = format!("postgres://takip:yanlis@{after}");
        assert_eq!(test(&cfg(&wrong)).kind, Auth);
        assert_eq!(test(&cfg(&format!("{url}_yok"))).kind, Database);
        assert_eq!(test(&cfg("postgres://a:b@127.0.0.1:1/x")).kind, Unreachable);
    }
}
