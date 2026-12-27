//! Aylık analiz ve kural tabanlı optimizasyon önerileri.

use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Row {
    pub provider: String,
    pub model: String,
    pub calls: i64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl Row {
    pub fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

#[derive(Debug, Serialize)]
pub struct MonthlyReport {
    pub month: String,
    pub by_model: Vec<Row>,
    pub top_projects: Vec<(String, i64)>,
    /// Saat (0-23, yerel değil UTC) başına token.
    pub by_hour: Vec<i64>,
    /// Pencerenin %90 üstüne çıktığı gün sayısı (araç, pencere, gün).
    pub near_limit_days: Vec<(String, String, i64)>,
    pub recommendations: Vec<String>,
}

pub fn month_range(year: i32, month: u32) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    let end = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap()
    };
    (
        Utc.from_utc_datetime(&start.and_hms_opt(0, 0, 0).unwrap()),
        Utc.from_utc_datetime(&end.and_hms_opt(0, 0, 0).unwrap()),
    )
}

pub fn monthly(store: &Store, year: i32, month: u32) -> Result<MonthlyReport> {
    let (a, b) = month_range(year, month);
    let (a, b) = (a.to_rfc3339(), b.to_rfc3339());
    let c = &store.conn;

    let mut st = c.prepare(
        "SELECT provider, IFNULL(model,'?'), COUNT(*), SUM(input), SUM(output), SUM(cache_read), SUM(cache_write)
         FROM token_events WHERE ts>=?1 AND ts<?2 GROUP BY 1,2 ORDER BY SUM(input+output+cache_read+cache_write) DESC",
    )?;
    let by_model: Vec<Row> = st
        .query_map([&a, &b], |r| {
            Ok(Row {
                provider: r.get(0)?,
                model: r.get(1)?,
                calls: r.get(2)?,
                input: r.get(3)?,
                output: r.get(4)?,
                cache_read: r.get(5)?,
                cache_write: r.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;

    let mut st = c.prepare(
        "SELECT IFNULL(cwd,'?'), SUM(input+output+cache_read+cache_write) t FROM token_events
         WHERE ts>=?1 AND ts<?2 GROUP BY 1 ORDER BY t DESC LIMIT 8",
    )?;
    let top_projects = st.query_map([&a, &b], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;

    let mut by_hour = vec![0i64; 24];
    let mut st = c.prepare(
        "SELECT CAST(substr(ts,12,2) AS INTEGER), SUM(input+output+cache_read+cache_write)
         FROM token_events WHERE ts>=?1 AND ts<?2 GROUP BY 1",
    )?;
    for r in st.query_map([&a, &b], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (h, t) = r?;
        if (0..24).contains(&h) {
            by_hour[h as usize] = t;
        }
    }

    let mut st = c.prepare(
        "SELECT provider, kind, COUNT(DISTINCT substr(ts,1,10)) FROM usage_snapshots
         WHERE ts>=?1 AND ts<?2 AND used_percent>=90 GROUP BY 1,2",
    )?;
    let near_limit_days = st
        .query_map([&a, &b], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;

    let mut rep = MonthlyReport {
        month: format!("{year}-{month:02}"),
        by_model,
        top_projects,
        by_hour,
        near_limit_days,
        recommendations: vec![],
    };
    rep.recommendations = recommend(&rep);
    Ok(rep)
}

fn recommend(r: &MonthlyReport) -> Vec<String> {
    let mut out = vec![];
    let total: i64 = r.by_model.iter().map(|x| x.total()).sum();
    if total == 0 {
        return vec!["Bu ay için henüz veri yok. Widget açık kaldıkça veri birikir.".into()];
    }

    // 1) Önbellek verimliliği
    for row in &r.by_model {
        let prompt = row.input + row.cache_read + row.cache_write;
        if prompt > 1_000_000 {
            let hit = row.cache_read as f64 / prompt as f64;
            if hit < 0.5 {
                out.push(format!(
                    "{} / {}: önbellek isabet oranı %{:.0}. Uzun oturumları bölmek yerine aynı oturumda devam etmek ve sabit sistem talimatları kullanmak maliyeti düşürür.",
                    row.provider, row.model, hit * 100.0
                ));
            }
        }
    }

    // 2) Pahalı modelin kısa işlerde kullanımı
    for row in &r.by_model {
        let m = row.model.to_lowercase();
        if (m.contains("opus") || m.contains("fable")) && row.calls > 50 {
            let avg_out = row.output as f64 / row.calls as f64;
            if avg_out < 300.0 {
                out.push(format!(
                    "{}: ortalama yanıt {:.0} token. Kısa soru/cevaplar için daha küçük bir model (Sonnet/Haiku) seçmek limiti daha geç doldurur.",
                    row.model, avg_out
                ));
            }
        }
    }

    // 3) Limit sınırına sık dayanma
    for (prov, kind, days) in &r.near_limit_days {
        if *days >= 3 {
            let alt = if prov == "codex" { "Claude Code" } else { "Codex" };
            out.push(format!(
                "{prov} {kind} penceresi bu ay {days} gün %90'ı aştı. Devir tercih sırasında {alt}'i öne almak veya devir eşiğini %80'e çekmek kesintiyi azaltır."
            ));
        }
    }

    // 4) Araç dengesizliği
    let mut per_provider: std::collections::BTreeMap<&str, i64> = Default::default();
    for row in &r.by_model {
        *per_provider.entry(&row.provider).or_default() += row.total();
    }
    if per_provider.len() > 1 {
        if let Some((p, t)) = per_provider.iter().max_by_key(|x| x.1) {
            let share = *t as f64 / total as f64;
            if share > 0.85 {
                out.push(format!(
                    "Kullanımın %{:.0}'i {p} üzerinde. Diğer aboneliklerin kotası boşa gidiyor; rutin işleri onlara yönlendirmeyi düşünün.",
                    share * 100.0
                ));
            }
        }
    }

    // 5) Yoğun saatler
    if let Some((h, _)) = r.by_hour.iter().enumerate().max_by_key(|x| x.1) {
        out.push(format!(
            "En yoğun saat {h:02}:00 UTC. 5 saatlik pencereyi bu saatten hemen önce başlatmak (kısa bir istekle) sıfırlanmayı yoğun döneme denk getirir."
        ));
    }

    let _ = Utc::now().month();
    out
}
