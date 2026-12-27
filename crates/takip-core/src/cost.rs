//! Maliyet tahmini: token olayları × model fiyatı = API eşdeğeri dolar.
//!
//! Saf hesap; tek dosya erişimi isteğe bağlı `TAKIP_HOME/prices.json`. Veriyi
//! `crate::collect_cost` toplar. Fiyatlar USD / 1 milyon token. Abonelik planlarında
//! gerçek ödeme değildir.

use crate::model::TokenEvent;
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Uzun bağlam kademesi: istemin tamamı `over` token'ı aşarsa bu fiyatlar uygulanır.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LongTier {
    pub over: u64,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Price {
    /// Model adında aranan desen (küçük harf).
    pub model: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    /// 1 saatlik önbellek yazımı; yoksa `cache_write`.
    #[serde(default)]
    pub cache_write_1h: Option<f64>,
    /// Hızlı kipte tüm fiyatların çarpanı; yoksa 1.
    #[serde(default)]
    pub fast_multiplier: Option<f64>,
    #[serde(default)]
    pub long: Option<LongTier>,
}

fn p(model: &str, input: f64, output: f64, cache_read: f64, cache_write: f64) -> Price {
    Price { model: model.into(), input, output, cache_read, cache_write, cache_write_1h: None, fast_multiplier: None, long: None }
}

/// Anthropic: 5 dakikalık yazım 1,25×, 1 saatlik yazım 2× girdi fiyatı.
fn claude(model: &str, input: f64, output: f64, cache_read: f64) -> Price {
    Price { cache_write_1h: Some(input * 2.0), ..p(model, input, output, cache_read, input * 1.25) }
}

fn fast(x: Price) -> Price {
    Price { fast_multiplier: Some(2.0), ..x }
}

fn long(x: Price, over: u64, input: f64, output: f64, cache_read: f64, cache_write: f64) -> Price {
    Price { long: Some(LongTier { over, input, output, cache_read, cache_write }), ..x }
}

/// OpenAI'ın 272K girdiyi aşan isteklerde uyguladığı kademe: girdi/önbellek 2×, çıktı 1,5×.
fn gpt_long(x: Price) -> Price {
    let (i, o, r, w) = (x.input * 2.0, x.output * 1.5, x.cache_read * 2.0, x.cache_write * 2.0);
    long(x, 272_000, i, o, r, w)
}

/// Yerleşik fiyat tablosu.
pub fn builtin() -> Vec<Price> {
    let mut v = vec![
        // Anthropic — kaynak: claude-api başvurusu, 2026-12-10 tarihli.
        fast(claude("claude-fable-5-2", 8.0, 40.0, 0.20)),
        claude("claude-mythos-5-2", 8.0, 40.0, 0.20),
        claude("claude-fable-5-1", 10.0, 50.0, 0.25),
        claude("claude-mythos-5-1", 10.0, 50.0, 0.25),
        claude("claude-fable-5", 10.0, 50.0, 1.0),
        claude("claude-mythos-5", 10.0, 50.0, 1.0),
        claude("claude-opus-5-6", 4.0, 20.0, 0.20),
        fast(claude("claude-opus-5-5", 4.0, 20.0, 0.20)),
        fast(claude("claude-opus-5", 5.0, 25.0, 0.50)),
        claude("claude-opus-4-8", 5.0, 25.0, 0.50),
        claude("claude-opus-4-7", 5.0, 25.0, 0.50),
        claude("claude-opus-4-6", 5.0, 25.0, 0.50),
        claude("claude-sonnet-5-6", 2.0, 10.0, 0.10),
        claude("claude-sonnet-5-5", 2.0, 10.0, 0.10),
        claude("claude-sonnet-5", 2.0, 10.0, 0.20),
        claude("claude-sonnet-4-6", 3.0, 15.0, 0.30),
        long(claude("claude-haiku-5-5", 0.10, 0.50, 0.01), 100_000, 0.50, 2.50, 0.05, 0.625),
        claude("claude-haiku-4-5", 1.0, 5.0, 0.10),
        // Eski Claude modelleri — yaklaşık, ezberden (başvuruda yok).
        claude("claude-opus-4-5", 5.0, 25.0, 0.50),
        claude("claude-opus-4-1", 15.0, 75.0, 1.50),
        claude("claude-opus-4", 15.0, 75.0, 1.50),
        claude("claude-sonnet-4-5", 3.0, 15.0, 0.30),
        claude("claude-sonnet-4", 3.0, 15.0, 0.30),
        claude("claude-3-7-sonnet", 3.0, 15.0, 0.30),
        claude("claude-3-5-sonnet", 3.0, 15.0, 0.30),
        claude("claude-3-5-haiku", 0.80, 4.0, 0.08),
    ];
    // OpenAI — kaynak: developers.openai.com/api/docs/pricing (standart kademe), 2026-12-27.
    for (m, i, o, r, w) in [
        ("gpt-6.3-astra", 8.0, 40.0, 0.40, 10.0),
        ("gpt-6.2-astra", 8.0, 40.0, 0.40, 10.0),
        ("gpt-6-astra", 10.0, 50.0, 1.0, 12.5),
        ("gpt-6.2-sol", 2.0, 10.0, 0.10, 2.5),
        ("gpt-6.1-sol", 2.0, 10.0, 0.10, 2.5),
        ("gpt-6-sol", 2.0, 10.0, 0.20, 2.5),
        ("gpt-6.1-terra", 1.0, 5.0, 0.05, 1.25),
        ("gpt-6-luna", 0.10, 0.50, 0.01, 0.125),
        ("gpt-5.6-sol", 5.0, 30.0, 0.50, 6.25),
        ("gpt-5.6-terra", 2.0, 12.0, 0.20, 2.5),
        ("gpt-5.6-luna", 0.20, 1.20, 0.02, 0.25),
        ("gpt-5.5", 5.0, 30.0, 0.50, 5.0),
        ("gpt-5.4", 2.5, 15.0, 0.25, 2.5),
    ] {
        v.push(gpt_long(p(m, i, o, r, w)));
    }
    v.extend([
        p("gpt-5.4-mini", 0.75, 4.50, 0.075, 0.75),
        p("gpt-5.4-nano", 0.20, 1.25, 0.02, 0.20),
        p("gpt-5.3-codex", 1.75, 14.0, 0.175, 1.75),
        p("gpt-5.2", 1.75, 14.0, 0.175, 1.75),
        p("gpt-5.1", 1.25, 10.0, 0.125, 1.25),
        // Eski OpenAI modelleri — yaklaşık, ezberden.
        p("gpt-5.2-codex", 1.75, 14.0, 0.175, 1.75),
        p("gpt-5.1-codex", 1.25, 10.0, 0.125, 1.25),
        p("gpt-5.1-codex-mini", 0.25, 2.0, 0.025, 0.25),
        p("gpt-5", 1.25, 10.0, 0.125, 1.25),
        p("gpt-5-mini", 0.25, 2.0, 0.025, 0.25),
        p("gpt-5-nano", 0.05, 0.40, 0.005, 0.05),
        p("gpt-5-pro", 15.0, 120.0, 15.0, 15.0),
        p("codex-mini", 1.50, 6.0, 0.375, 1.50),
        // Gemini — kaynak: aistudio.google.com/docs/pricing, 2026-12-27.
        // 3.6/3.8 Flash fiyatı 2026 sonuna kadar; 2027'de iki katına çıkıyor (prices.json ile güncellenebilir).
        p("gemini-3.8-flash", 0.75, 3.75, 0.075, 0.75),
        p("gemini-3.6-flash", 0.75, 3.75, 0.075, 0.75),
        p("gemini-3.5-flash-lite", 0.30, 2.50, 0.03, 0.30),
        long(p("gemini-3.1-pro", 2.0, 12.0, 0.20, 2.0), 200_000, 4.0, 18.0, 0.40, 4.0),
        p("gemini-3.1-flash-lite", 0.25, 1.50, 0.025, 0.25),
        p("gemini-3-flash", 0.50, 3.0, 0.05, 0.50),
        p("gemini-2.5-flash-lite", 0.10, 0.40, 0.01, 0.10),
        // Gemini 2.x — yaklaşık, ezberden.
        long(p("gemini-2.5-pro", 1.25, 10.0, 0.125, 1.25), 200_000, 2.50, 15.0, 0.25, 2.50),
        p("gemini-2.5-flash", 0.30, 2.50, 0.03, 0.30),
        p("gemini-2.0-flash", 0.10, 0.40, 0.025, 0.10),
    ]);
    v
}

fn valid(x: &Price) -> bool {
    let ok = |n: f64| n.is_finite() && n >= 0.0;
    !x.model.trim().is_empty()
        && [x.input, x.output, x.cache_read, x.cache_write].into_iter().all(ok)
        && x.cache_write_1h.is_none_or(ok)
        && x.fast_multiplier.is_none_or(ok)
        && x.long.as_ref().is_none_or(|l| [l.input, l.output, l.cache_read, l.cache_write].into_iter().all(ok))
}

/// Kullanıcı girdileri yerleşik tablonun üstüne biner: aynı desen değişir, yenisi eklenir.
/// Metin bozuksa yerleşik tablo ve uyarı döner.
pub fn merge(user: &str) -> (Vec<Price>, Option<String>) {
    let mut table = builtin();
    let list: Vec<Price> = match serde_json::from_str(user) {
        Ok(l) => l,
        Err(e) => return (table, Some(format!("prices.json okunamadı ({e}); yerleşik fiyatlar kullanıldı"))),
    };
    if !list.iter().all(valid) {
        return (table, Some("prices.json geçersiz değer içeriyor; yerleşik fiyatlar kullanıldı".into()));
    }
    for mut x in list {
        x.model = x.model.trim().to_lowercase();
        table.retain(|t| t.model != x.model);
        table.push(x);
    }
    (table, None)
}

/// `dir/prices.json` varsa yerleşik tabloyla birleştirir.
pub fn load(dir: &Path) -> (Vec<Price>, Option<String>) {
    match std::fs::read_to_string(dir.join("prices.json")) {
        Ok(s) => merge(&s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (builtin(), None),
        Err(e) => (builtin(), Some(format!("prices.json okunamadı ({e}); yerleşik fiyatlar kullanıldı"))),
    }
}

/// Desenden sonra gelen metin sürüm numarasını sürdürüyor mu? ("gpt-5" ↛ "gpt-5.4",
/// "claude-opus-4" ↛ "claude-opus-4-8"; tarih ekleri sürüm sayılmaz.)
fn continues_version(rest: &str) -> bool {
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).count();
    match rest.chars().next() {
        Some(c) if c.is_ascii_digit() => true,
        Some('.') => digits(&rest[1..]) > 0,
        Some('-') => matches!(digits(&rest[1..]), 1 | 2) && !rest[1..].trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(char::is_alphabetic),
        _ => false,
    }
}

/// En uzun eşleşen desen. Eşleşme yoksa fiyat bilinmiyor demektir.
pub fn find<'a>(table: &'a [Price], model: &str) -> Option<&'a Price> {
    let mut m = model.to_lowercase();
    // Bazı sağlayıcılar "claude-sonnet-4.5" yazar.
    if m.contains("claude") {
        m = m.replace('.', "-");
    }
    table
        .iter()
        .filter(|x| {
            let pat = if x.model.contains("claude") { x.model.replace('.', "-") } else { x.model.clone() };
            m.match_indices(&pat).any(|(i, _)| !continues_version(&m[i + pat.len()..]))
        })
        .max_by_key(|x| x.model.len())
}

/// Tek çağrının dolar karşılığı.
pub fn usd(price: &Price, e: &TokenEvent) -> f64 {
    let mut rates = (price.input, price.output, price.cache_read, price.cache_write, price.cache_write_1h.unwrap_or(price.cache_write));
    if let Some(l) = price.long.as_ref().filter(|l| e.input + e.cache_read + e.cache_write > l.over) {
        // 1 saatlik yazım, kısa kademedeki orana göre ölçeklenir.
        let ratio = if price.cache_write > 0.0 { rates.4 / price.cache_write } else { 1.0 };
        rates = (l.input, l.output, l.cache_read, l.cache_write, l.cache_write * ratio);
    }
    let one_hour = e.cache_write_1h.min(e.cache_write);
    let sum = e.input as f64 * rates.0
        + e.output as f64 * rates.1
        + e.cache_read as f64 * rates.2
        + (e.cache_write - one_hour) as f64 * rates.3
        + one_hour as f64 * rates.4;
    let mult = if e.fast { price.fast_multiplier.unwrap_or(1.0) } else { 1.0 };
    sum * mult / 1e6
}

/// Bir zaman aralığının toplamı. `usd` yalnız fiyatı bilinen token'ları kapsar.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq)]
pub struct Totals {
    pub usd: f64,
    pub tokens: u64,
    pub unknown_tokens: u64,
}

impl Totals {
    fn add(&mut self, tokens: u64, cost: Option<f64>) {
        self.tokens += tokens;
        match cost {
            Some(c) => self.usd += c,
            None => self.unknown_tokens += tokens,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Row {
    pub label: String,
    pub today: Totals,
    pub week: Totals,
    pub month: Totals,
}

impl Row {
    /// `age`: olayın günü bugünden kaç gün önce (0 = bugün).
    fn add(&mut self, age: i64, tokens: u64, cost: Option<f64>) {
        if age <= 0 {
            self.today.add(tokens, cost);
        }
        if age < 7 {
            self.week.add(tokens, cost);
        }
        self.month.add(tokens, cost);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CostReport {
    pub total: Row,
    pub by_tool: Vec<Row>,
    pub by_account: Vec<Row>,
    pub by_model: Vec<Row>,
    pub warning: Option<String>,
    pub generated_at: DateTime<Utc>,
}

/// Bir profilin olayları.
pub struct Input {
    pub tool: String,
    pub account: String,
    pub events: Vec<TokenEvent>,
}

fn sorted(m: HashMap<String, Row>) -> Vec<Row> {
    let mut v: Vec<Row> = m.into_values().collect();
    v.sort_by(|a, b| b.month.usd.total_cmp(&a.month.usd).then(b.month.tokens.cmp(&a.month.tokens)).then(a.label.cmp(&b.label)));
    v
}

/// Son 30 yerel günün raporu. Gün sınırı `now`'un zaman dilimindedir.
pub fn build<Tz: TimeZone>(inputs: &[Input], table: &[Price], now: DateTime<Tz>) -> CostReport {
    let tz = now.timezone();
    let today = now.date_naive();
    let mut total = Row { label: "Toplam".into(), ..Default::default() };
    let (mut tools, mut accounts, mut models) = (HashMap::new(), HashMap::new(), HashMap::new());
    for input in inputs {
        for e in &input.events {
            let age = (today - e.ts.with_timezone(&tz).date_naive()).num_days();
            let tokens = e.total();
            if age >= 30 || tokens == 0 {
                continue;
            }
            let model = e.model.as_deref().unwrap_or("(model belirtilmemiş)");
            let cost = e.model.as_deref().and_then(|m| find(table, m)).map(|x| usd(x, e));
            total.add(age, tokens, cost);
            for (map, label) in [(&mut tools, input.tool.as_str()), (&mut accounts, input.account.as_str()), (&mut models, model)] {
                let map: &mut HashMap<String, Row> = map;
                map.entry(label.to_string())
                    .or_insert_with(|| Row { label: label.into(), ..Default::default() })
                    .add(age, tokens, cost);
            }
        }
    }
    CostReport {
        total,
        by_tool: sorted(tools),
        by_account: sorted(accounts),
        by_model: sorted(models),
        warning: None,
        generated_at: now.with_timezone(&Utc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn ev(model: &str, ts: &str, input: u64, output: u64) -> TokenEvent {
        TokenEvent {
            provider: "x".into(),
            key: String::new(),
            session_id: None,
            model: Some(model.into()),
            cwd: None,
            ts: ts.parse().unwrap(),
            input,
            output,
            cache_read: 0,
            cache_write: 0,
            sidechain: false,
            cache_write_1h: 0,
            fast: false,
        }
    }

    fn name(model: &str) -> Option<String> {
        find(&builtin(), model).map(|x| x.model.clone())
    }

    #[test]
    fn matching_longest_and_version_safe() {
        assert_eq!(name("claude-opus-5-5").as_deref(), Some("claude-opus-5-5"));
        assert_eq!(name("claude-opus-5").as_deref(), Some("claude-opus-5"));
        assert_eq!(name("anthropic/claude-sonnet-4.5").as_deref(), Some("claude-sonnet-4-5"));
        assert_eq!(name("claude-haiku-4-5-20251001").as_deref(), Some("claude-haiku-4-5"));
        assert_eq!(name("claude-opus-4-20250514").as_deref(), Some("claude-opus-4"));
        assert_eq!(name("gpt-5-mini-2025-08-07").as_deref(), Some("gpt-5-mini"));
        assert_eq!(name("gpt-5.1-codex-max").as_deref(), Some("gpt-5.1-codex"));
        assert_eq!(name("GPT-6.1-Sol").as_deref(), Some("gpt-6.1-sol"));
        // Tabloda olmayan yeni sürüm eskisinin fiyatını almaz.
        assert_eq!(name("claude-opus-5-9"), None);
        assert_eq!(name("gpt-5.9"), None);
        assert_eq!(name("llama-4"), None);
    }

    #[test]
    fn cache_fast_and_long_prices() {
        let t = builtin();
        let mut e = ev("claude-opus-5-5", "2026-12-27T10:00:00Z", 1_000_000, 1_000_000);
        e.cache_read = 1_000_000;
        e.cache_write = 2_000_000;
        e.cache_write_1h = 1_000_000;
        // 4 + 20 + 0,20 + 5 (5 dk) + 8 (1 sa)
        assert!((usd(find(&t, "claude-opus-5-5").unwrap(), &e) - 37.2).abs() < 1e-9);
        e.fast = true;
        assert!((usd(find(&t, "claude-opus-5-5").unwrap(), &e) - 74.4).abs() < 1e-9);
        let small = ev("gpt-6-sol", "2026-12-27T10:00:00Z", 100_000, 100_000);
        let big = ev("gpt-6-sol", "2026-12-27T10:00:00Z", 300_000, 100_000);
        let sol = find(&t, "gpt-6-sol").unwrap();
        assert!((usd(sol, &small) - 1.2).abs() < 1e-9);
        assert!((usd(sol, &big) - (0.3 * 4.0 + 0.1 * 15.0)).abs() < 1e-9);
    }

    #[test]
    fn unknown_model_is_counted_not_priced() {
        let now: DateTime<Utc> = "2026-12-27T12:00:00Z".parse().unwrap();
        let input = Input { tool: "T".into(), account: "A".into(), events: vec![ev("gizemli-1", "2026-12-27T10:00:00Z", 10, 5)] };
        let r = build(&[input], &builtin(), now);
        assert_eq!(r.total.today, Totals { usd: 0.0, tokens: 15, unknown_tokens: 15 });
        assert_eq!(r.by_model[0].label, "gizemli-1");
    }

    #[test]
    fn day_and_week_boundaries_are_local() {
        let tz = FixedOffset::east_opt(3 * 3600).unwrap();
        // Yerel: 27 Aralık 01:00.
        let now = tz.with_ymd_and_hms(2026, 12, 27, 1, 0, 0).unwrap();
        let events = [
            "2026-12-26T21:00:00Z", // yerel 27'si 00:00 → bugün
            "2026-12-26T20:59:59Z", // yerel 26'sı → hafta
            "2026-12-20T21:00:00Z", // yerel 21'i → haftanın ilk günü
            "2026-12-20T20:59:59Z", // yerel 20'si → yalnız 30 gün
            "2026-11-27T21:00:00Z", // yerel 28 Kasım → 30 günün ilk günü
            "2026-11-27T20:59:59Z", // dışarıda
        ]
        .map(|ts| ev("claude-opus-5-5", ts, 1, 0))
        .to_vec();
        let r = build(&[Input { tool: "T".into(), account: "A".into(), events }], &builtin(), now);
        assert_eq!((r.total.today.tokens, r.total.week.tokens, r.total.month.tokens), (1, 3, 5));
    }

    #[test]
    fn groups_by_tool_account_and_model() {
        let now: DateTime<Utc> = "2026-12-27T12:00:00Z".parse().unwrap();
        let ts = "2026-12-27T10:00:00Z";
        let inputs = [
            Input { tool: "Claude".into(), account: "a".into(), events: vec![ev("claude-opus-5-5", ts, 1_000_000, 0)] },
            Input { tool: "Claude".into(), account: "b".into(), events: vec![ev("claude-sonnet-5-6", ts, 1_000_000, 0)] },
            Input { tool: "Codex".into(), account: "c".into(), events: vec![ev("claude-opus-5-5", ts, 500_000, 0)] },
        ];
        let r = build(&inputs, &builtin(), now);
        let view = |v: &[Row]| v.iter().map(|x| (x.label.clone(), x.today.usd)).collect::<Vec<_>>();
        assert_eq!(view(&r.by_tool), [("Claude".into(), 6.0), ("Codex".into(), 2.0)]);
        assert_eq!(view(&r.by_account), [("a".into(), 4.0), ("b".into(), 2.0), ("c".into(), 2.0)]);
        assert_eq!(view(&r.by_model), [("claude-opus-5-5".into(), 6.0), ("claude-sonnet-5-6".into(), 2.0)]);
        assert_eq!(r.total.month.usd, 8.0);
    }

    #[test]
    fn user_prices_override_and_broken_file_falls_back() {
        let (t, w) = merge(r#"[{"model":"Gizemli","input":1,"output":2,"cache_read":0,"cache_write":1},
                               {"model":"claude-opus-5-5","input":9,"output":9,"cache_read":9,"cache_write":9}]"#);
        assert!(w.is_none());
        assert_eq!(find(&t, "gizemli-1").map(|x| x.output), None, "sürüm eki yeni modeldir");
        assert_eq!(find(&t, "gizemli").unwrap().output, 2.0);
        assert_eq!(find(&t, "claude-opus-5-5").unwrap().input, 9.0);
        for bad in ["{bozuk", r#"[{"model":"x","input":-1,"output":1,"cache_read":1,"cache_write":1}]"#] {
            let (t, w) = merge(bad);
            assert_eq!(t, builtin());
            assert!(w.is_some());
        }
    }
}
