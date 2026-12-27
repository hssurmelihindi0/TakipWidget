//! Yerel SQLite deposu: `~/.takip/takip.db`.

use crate::model::{Snapshot, TokenEvent};
use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};

pub struct Store {
    pub conn: Connection,
}

impl Store {
    pub fn open_default() -> Result<Self> {
        std::fs::create_dir_all(crate::data_dir())?;
        Self::open(&crate::data_dir().join("takip.db"))
    }

    pub fn open(path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS usage_snapshots(
               ts TEXT NOT NULL, device TEXT NOT NULL, provider TEXT NOT NULL, account TEXT,
               kind TEXT NOT NULL, used_percent REAL, tokens_used INTEGER, resets_at TEXT, source TEXT);
             CREATE INDEX IF NOT EXISTS ix_usage_ts ON usage_snapshots(ts);
             CREATE TABLE IF NOT EXISTS token_events(
               provider TEXT NOT NULL, key TEXT NOT NULL, session_id TEXT, model TEXT, cwd TEXT,
               ts TEXT NOT NULL, input INTEGER, output INTEGER, cache_read INTEGER, cache_write INTEGER,
               PRIMARY KEY(provider, key));
             CREATE INDEX IF NOT EXISTS ix_tok_ts ON token_events(ts);
             CREATE TABLE IF NOT EXISTS handoffs(
               id TEXT PRIMARY KEY, ts TEXT NOT NULL, from_provider TEXT, to_provider TEXT,
               session_id TEXT, cwd TEXT, mode TEXT, package_path TEXT);
             CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT);",
        )?;
        Ok(Self { conn })
    }

    /// Anlık görüntüyü kaydeder. Aynı değer tekrar ediyorsa satır yazmaz (dosya küçük kalsın).
    pub fn record_snapshot(&self, s: &Snapshot) -> Result<usize> {
        let mut n = 0;
        let mut last = self.conn.prepare(
            "SELECT used_percent, tokens_used FROM usage_snapshots
             WHERE device=?1 AND provider=?2 AND IFNULL(account,'')=IFNULL(?3,'') AND kind=?4
             ORDER BY ts DESC LIMIT 1",
        )?;
        for p in &s.providers {
            for w in &p.windows {
                let prev: Option<(Option<f64>, Option<i64>)> = last
                    .query_row(params![s.device, w.provider, w.account, w.kind.as_str()], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })
                    .ok();
                let cur = (w.used_percent, w.tokens_used.map(|t| t as i64));
                if prev == Some(cur) {
                    continue;
                }
                self.conn.execute(
                    "INSERT INTO usage_snapshots VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![
                        s.taken_at.to_rfc3339(),
                        s.device,
                        w.provider,
                        w.account,
                        w.kind.as_str(),
                        w.used_percent,
                        w.tokens_used.map(|t| t as i64),
                        w.resets_at.map(|r| r.to_rfc3339()),
                        w.source
                    ],
                )?;
                n += 1;
            }
        }
        Ok(n)
    }

    pub fn insert_events(&mut self, events: &[TokenEvent]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut n = 0;
        {
            let mut st = tx.prepare(
                "INSERT OR IGNORE INTO token_events VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            )?;
            for e in events {
                n += st.execute(params![
                    e.provider,
                    e.key,
                    e.session_id,
                    e.model,
                    e.cwd,
                    e.ts.to_rfc3339(),
                    e.input as i64,
                    e.output as i64,
                    e.cache_read as i64,
                    e.cache_write as i64
                ])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    pub fn meta_get(&self, k: &str) -> Option<String> {
        self.conn.query_row("SELECT v FROM meta WHERE k=?1", [k], |r| r.get(0)).ok()
    }
    pub fn meta_set(&self, k: &str, v: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO meta VALUES(?1,?2)", [k, v])?;
        Ok(())
    }

    /// Adaptörlerden token olaylarını artımlı içe aktarır (son içe aktarmadan bu yana).
    pub fn ingest(&mut self, default_since: DateTime<Utc>) -> Result<usize> {
        let mut total = 0;
        for (prof, p) in crate::providers::all() {
            if !p.detect() {
                continue;
            }
            let key = if prof.is_default() { format!("ingest:{}", p.id()) } else { format!("ingest:{}", prof.id) };
            let since = self
                .meta_get(&key)
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|d| d.with_timezone(&Utc) - chrono::Duration::hours(1))
                .unwrap_or(default_since);
            let started = Utc::now();
            let ev = p.token_events(since)?;
            total += self.insert_events(&ev)?;
            self.meta_set(&key, &started.to_rfc3339())?;
        }
        Ok(total)
    }
}
