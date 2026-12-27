//! Geliştirme/hata ayıklama CLI'ı.
//!   takip usage      — kota pencereleri
//!   takip sessions   — son 24 saatin oturumları
//!   takip collect    — anlık görüntü + token olaylarını SQLite'a yaz
//!   takip report [YYYY-MM] — aylık analiz
//!   takip json       — widget'ın aldığı tam anlık görüntü
//!   takip profiles   — hesap profilleri
//!   takip cost       — son 30 günün API eşdeğeri maliyeti
//!   takip package <profil> <oturum> [hedef-profil] — devir paketini yazdır (başlatmaz)
//!   takip auto-sim <snapshot.json> [fail] — otomatik devir çalıştırıcısını verilen anlık görüntüyle
//!     dener; devir eylemi SAHTEDİR (hiçbir araç açılmaz). TAKIP_HOME'daki ayar ve veritabanını kullanır.

use chrono::{Datelike, Duration, Local, Utc};
use takip_core::{collect, handoff, profiles, providers, report, store::Store};

fn bar(p: f64) -> String {
    let n = (p / 5.0).round().clamp(0.0, 20.0) as usize;
    format!("[{}{}]", "█".repeat(n), "·".repeat(20 - n))
}

fn main() -> anyhow::Result<()> {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "usage".into());
    match cmd.as_str() {
        "json" => println!("{}", serde_json::to_string_pretty(&collect(Duration::hours(24)))?),
        "usage" | "sessions" => {
            let snap = collect(Duration::hours(24));
            for p in &snap.providers {
                println!("\n== {} [{}] {}", p.name, p.profile_label, if p.installed { "" } else { "(henüz kullanılmadı)" });
                if let Some(e) = &p.error {
                    println!("  ! {e}");
                }
                if cmd == "usage" {
                    for w in &p.windows {
                        let reset = w
                            .resets_at
                            .map(|r| {
                                let left = r - Utc::now();
                                format!(
                                    "{} ({}s {}dk kaldı)",
                                    r.with_timezone(&Local).format("%a %H:%M"),
                                    left.num_hours(),
                                    left.num_minutes() % 60
                                )
                            })
                            .unwrap_or_else(|| "-".into());
                        let pct = w.used_percent.map(|p| format!("{} {:>5.1}%", bar(p), p)).unwrap_or_else(|| "      (yüzde yok)          ".into());
                        let tok = w.tokens_used.map(|t| format!("{:.1}M tok", t as f64 / 1e6)).unwrap_or_default();
                        println!(
                            "  {:<9} {:<10} {pct}  {tok:>10}  sıfırlanma: {reset}  [{}] {}",
                            w.kind.as_str(),
                            w.account.as_deref().map(|a| &a[..a.len().min(8)]).unwrap_or("varsayılan"),
                            w.source, w.label.as_deref().unwrap_or("")
                        );
                    }
                } else {
                    for s in &p.sessions {
                        println!(
                            "  {} {} {:<36} {:<20} {}",
                            if s.active { "●" } else { "○" },
                            &s.id,
                            s.title.as_deref().unwrap_or(&s.id).chars().take(36).collect::<String>(),
                            s.origin.as_deref().unwrap_or("-"),
                            s.cwd.as_deref().unwrap_or("-")
                        );
                    }
                }
            }
        }
        "collect" => {
            let mut st = Store::open_default()?;
            let snap = collect(Duration::hours(24));
            let n = st.record_snapshot(&snap)?;
            let e = st.ingest(Utc::now() - Duration::days(35))?;
            println!("{n} kota kaydı, {e} yeni token olayı yazıldı → {}", takip_core::data_dir().display());
        }
        "report" => {
            let st = Store::open_default()?;
            let now = Local::now();
            let (y, m) = match std::env::args().nth(2) {
                Some(s) => {
                    let (a, b) = s.split_once('-').expect("YYYY-MM");
                    (a.parse()?, b.parse()?)
                }
                None => (now.year(), now.month()),
            };
            let r = report::monthly(&st, y, m)?;
            println!("Aylık rapor {}\n", r.month);
            for row in &r.by_model {
                println!(
                    "  {:<12} {:<22} {:>6} çağrı  {:>8.1}M token  (çıktı {:.1}M, cache okuma {:.1}M)",
                    row.provider, row.model, row.calls,
                    row.total() as f64 / 1e6, row.output as f64 / 1e6, row.cache_read as f64 / 1e6
                );
            }
            println!("\nEn çok token harcayan projeler:");
            for (p, t) in &r.top_projects {
                println!("  {:>8.1}M  {p}", *t as f64 / 1e6);
            }
            println!("\nÖneriler:");
            for s in &r.recommendations {
                println!("  • {s}");
            }
        }
        "term-test" => {
            // Terminal başlatmayı zararsız bir komutla dener (araç çalıştırmaz).
            let p = profiles::get(&std::env::args().nth(2).unwrap_or("codex:default".into())).expect("profil yok");
            let env = p.env();
            let f = takip_core::launch::open_terminal(
                Some(std::path::Path::new("/tmp")),
                &env,
                &["sh".into(), "-c".into(), "echo TakipWidget terminal testi; pwd; env | grep -E 'CODEX_HOME|CLAUDE_CONFIG_DIR|XDG_DATA_HOME' || echo '(varsayilan profil)'; command -v codex claude agy".into()],
                "TakipWidget test",
            )?;
            println!("betik: {}\n{}", f.display(), std::fs::read_to_string(&f)?);
        }
        "sync-login" | "sync-verify" | "sync" | "sync-logout" | "set-key" | "remote-send" | "remote-request" | "inbox" | "fulfill" | "accept" | "chat-remote" | "cmd-run" | "cmd-results" => {
            let settings = takip_core::settings::Settings::load();
            let cfg = settings.sync.as_ref().ok_or_else(|| anyhow::anyhow!("settings.json içinde sync ayarı yok"))?;
            let c = takip_core::sync::Client::new(cfg)?;
            let a: Vec<String> = std::env::args().skip(2).collect();
            match cmd.as_str() {
                "sync-login" => {
                    c.send_code(&a[0])?;
                    println!("Kod gönderildi: {}", a[0]);
                }
                "sync-verify" => {
                    let s = c.verify_code(&a[0], &a[1])?;
                    println!("Giriş yapıldı: {:?}", s.email);
                }
                "sync-logout" => takip_core::sync::sign_out()?,
                "set-key" => {
                    c.set_passphrase(&a[0])?;
                    println!("Şifreleme anahtarı kaydedildi");
                }
                // remote-send <profil> <oturum> <hedef-cihaz-id> <hedef-profil>
                "remote-send" => {
                    let p = takip_core::handoff::prepare(&a[0], &a[1], &a[3])?;
                    c.send_handoff(&p, &a[2], &a[3])?;
                    println!("Gönderildi ({} karakter paket)", p.package.len());
                }
                // remote-request <kaynak-cihaz-id> <oturum-id> <hedef-profil>
                "remote-request" => {
                    let dev = c.pull()?.into_iter().find(|d| d.id == a[0]).ok_or_else(|| anyhow::anyhow!("cihaz yok"))?;
                    let s = dev.sessions.iter().find(|s| s.session_id == a[1]).ok_or_else(|| anyhow::anyhow!("oturum yok"))?;
                    c.request_handoff(&a[0], s, &a[2])?;
                    println!("İstek gönderildi");
                }
                // chat-remote <cihaz-id> <oturum-id> open|message [metin]
                "chat-remote" => {
                    let dev = c.pull()?.into_iter().find(|d| d.id == a[0]).ok_or_else(|| anyhow::anyhow!("cihaz yok"))?;
                    let s = dev.sessions.iter().find(|s| s.session_id == a[1]).ok_or_else(|| anyhow::anyhow!("oturum yok"))?;
                    let id = c.send_command(&a[0], s, &a[2], a.get(3).map(String::as_str), false)?;
                    println!("Komut gönderildi: {id}");
                }
                "cmd-run" => {
                    for cmd in c.commands_for_me()? {
                        println!("ÇALIŞTIR {} {} {}", cmd.id, cmd.kind, cmd.session_id);
                        takip_core::chat::run_remote(&c, &cmd);
                    }
                }
                "cmd-results" => {
                    for r in c.take_command_results()? {
                        println!("SONUÇ {} ok={} çıktı={:?} hata={:?}", r.id, r.ok, r.output, r.error);
                    }
                }
                "inbox" | "fulfill" | "accept" => {
                    let (req, inc) = c.handoff_inbox()?;
                    for h in &req {
                        println!("İSTENEN  {} {} → {} ({})", h.id, h.session_id, h.to_profile, h.status);
                        if cmd == "fulfill" {
                            c.fulfill_request(h, &h.to_profile)?;
                            println!("  paket hazırlandı ve gönderildi");
                        }
                    }
                    for h in &inc {
                        println!("GELEN    {} {} → {} ({})", h.id, h.session_id, h.to_profile, h.status);
                        if cmd == "inbox" {
                            // Yalnızca çöz ve göster (başlatmadan).
                            let key = takip_core::crypto::load_key().ok_or_else(|| anyhow::anyhow!("anahtar yok"))?;
                            match takip_core::crypto::decrypt(&key, h.package.as_deref().unwrap_or("")) {
                                Ok(p) => println!("  çözüldü: {} karakter; ilk satır: {}", p.len(), p.lines().next().unwrap_or("")),
                                Err(e) => println!("  çözülemedi: {e}"),
                            }
                        }
                        if cmd == "accept" && a.first().is_some_and(|id| id == &h.id) {
                            match c.accept(h, "cli") {
                                Ok(r) => println!("  başlatıldı: {}", r.package_path.display()),
                                Err(e) => println!("  başarısız: {e}"),
                            }
                        }
                    }
                }
                _ => {
                    let st = takip_core::sync::run(&collect(Duration::hours(24)), Some(cfg), &Default::default());
                    if let Some(e) = &st.error {
                        println!("HATA: {e}");
                    }
                    for d in &st.devices {
                        println!(
                            "{} {} {} ({}){}: {} pencere, {} oturum",
                            &d.id[..8],
                            if d.online { "●" } else { "○" },
                            d.name,
                            d.os.as_deref().unwrap_or("?"),
                            if d.this_device { " [bu cihaz]" } else { "" },
                            d.windows.len(),
                            d.sessions.len()
                        );
                    }
                }
            }
        }
        "cost" => {
            let started = std::time::Instant::now();
            let r = takip_core::collect_cost();
            let line = |x: &takip_core::cost::Row| {
                println!(
                    "  {:<34} bugün ${:>9.2}  7g ${:>9.2}  30g ${:>9.2}  ({:.1}M token, fiyatsız {:.1}M)",
                    x.label, x.today.usd, x.week.usd, x.month.usd,
                    x.month.tokens as f64 / 1e6, x.month.unknown_tokens as f64 / 1e6
                )
            };
            println!("API fiyatıyla eşdeğer tahmin ({} ms)", started.elapsed().as_millis());
            line(&r.total);
            for (title, rows) in [("Araç", &r.by_tool), ("Hesap", &r.by_account), ("Model", &r.by_model)] {
                println!("{title}:");
                rows.iter().for_each(&line);
            }
            if let Some(w) = &r.warning {
                println!("! {w}");
            }
        }
        "profiles" => {
            for p in profiles::all() {
                println!("  {:<24} {}", p.id, p.data_root().display());
            }
        }
        "package" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let from = profiles::get(a.first().expect("profil")).expect("profil yok");
            let to = profiles::get(a.get(2).map(String::as_str).unwrap_or("codex:default")).expect("hedef yok");
            let src = providers::for_profile(&from).unwrap();
            let sid = a.get(1).expect("oturum id");
            let msgs = src.transcript(sid)?;
            let cwd = src.sessions(Utc::now() - Duration::days(30))?.into_iter().find(|s| &s.id == sid).and_then(|s| s.cwd);
            println!("{}", handoff::build_package(&handoff::profile_label(&from), &handoff::profile_label(&to), sid, &from.provider, cwd.as_deref(), &msgs));
        }
        "auto-sim" => {
            use takip_core::autohandoff::{self, TargetInfo};
            let a: Vec<String> = std::env::args().skip(2).collect();
            let snap: takip_core::model::Snapshot = serde_json::from_str(&std::fs::read_to_string(a.first().expect("snapshot.json"))?)?;
            let fail = a.get(1).is_some_and(|x| x == "fail");
            let settings = takip_core::settings::Settings::load();
            let store = Store::open_default()?;
            // Hedefler anlık görüntüdeki profillerdir; hepsi "başlatılabilir" sayılır.
            let targets: Vec<TargetInfo> = snap
                .providers
                .iter()
                .map(|p| TargetInfo { profile_id: p.profile_id.clone(), provider: p.id.clone(), label: p.profile_id.clone(), launchable: true })
                .collect();
            let mut exec = |d: &autohandoff::Decision| -> Result<String, String> {
                println!("  [sahte devir] {} / {} → {}", d.from_profile, d.session_id, d.to_profile.as_deref().unwrap_or("?"));
                if fail { Err("sahte hata".into()) } else { Ok("sahte-paket.md".into()) }
            };
            let out = autohandoff::run(&store, &snap, &targets, &settings.auto_handoff, Utc::now(), &mut exec)?;
            println!("kip: {:?}, yeni karar: {}", settings.auto_handoff.mode, out.len());
            for (k, d) in &out {
                println!("  {:?} {:?} {} → {:?}: {}", k, d.outcome, d.session_key, d.to_profile, d.reason);
            }
            println!("geçmiş: {}", autohandoff::history(&store, 10).len());
        }
        _ => eprintln!("kullanım: takip [usage|sessions|collect|report [YYYY-MM]|json|profiles|cost|package|auto-sim]"),
    }
    Ok(())
}
