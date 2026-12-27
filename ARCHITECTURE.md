# TakipWidget — Mimari

Birden fazla AI aracının (Claude Code, Claude Desktop, Codex CLI/Desktop, Gemini CLI, OpenCode, web sohbetleri)
kota/limit durumunu, hesaplarını ve oturumlarını tek bir masaüstü widget'ından, birden fazla cihaz üzerinden
takip eden; kota bitmeye yaklaşınca işi başka araca devredebilen uygulama.

## 1. Kararlar

| Konu | Karar | Neden |
|---|---|---|
| Uygulama | **Tauri 2** (Rust çekirdek + TS arayüz) | Win/Mac/Linux, ~10 MB, tray + always-on-top widget |
| Çekirdek | Ayrı Rust crate: `crates/takip-core` | Tauri olmadan test edilebilir, CLI'dan da çalışır |
| Yerel depo | **SQLite** (`~/.takip/takip.db`) | Tek küçük dosya; aylık analiz için yeterli |
| Senkron | **Supabase** (Postgres + Auth) ya da **kendi Postgres sunucunuz** (Docker) | Bulut ya da şirket ağı içinde cihazlar arası durum; sohbet içerikleri uçtan uca şifreli |
| Devir (handoff) | Ayarlardan: `manual` / `notify` (uyarı + tek tık) / `auto` | Kullanıcı tercihi |

## 2. Bileşenler

```
┌───────────── Cihaz A (Mac) ──────────────┐        ┌──────── Supabase ────────┐
│  Widget UI (TS)  ◄── Tauri IPC ──►  Core │        │ devices                  │
│                                     │    │  push  │ usage_snapshots          │
│  Providers (adapter):               │    ├───────►│ sessions                 │
│   claude_code  codex  gemini        │    │◄───────┤ handoffs   (Realtime)    │
│   opencode     claude_desktop       │    │  sub   └──────────▲───────────────┘
│   browser_ext (localhost köprüsü)   │    │                   │
│  Store (SQLite) · Scheduler · Vault │    │        ┌──────────┴── Cihaz B (Win) ──┐
└──────────────────────────────────────────┘        │  aynı uygulama               │
       ▲  127.0.0.1:47821                            └──────────────────────────────┘
       │
 Tarayıcı eklentisi (claude.ai / chatgpt.com / gemini.google.com kullanım sayfaları)
```

### 2.1 Provider (adaptör) sözleşmesi

Her araç bir `Provider` implementasyonudur. Yeni araç (ör. başka bir açık kaynak desktop) eklemek = yeni bir dosya.

```rust
trait Provider {
    fn id(&self) -> &'static str;
    fn detect(&self) -> bool;                       // makinede kurulu mu
    fn usage(&self) -> Vec<LimitWindow>;            // 5 saat / haftalık / günlük pencereler
    fn sessions(&self) -> Vec<SessionInfo>;         // aktif + son oturumlar
    fn transcript(&self, id) -> Option<Transcript>; // devir paketi için
    fn launch(&self, ctx: &HandoffPackage, profile) // bu araçta devam ettir
}
```

### 2.2 Veri kaynakları (araştırıldı)

| Araç | Kota verisi | Oturumlar | Güvenilirlik |
|---|---|---|---|
| **Codex CLI + Codex Desktop** | `~/.codex/sessions/**/rollout-*.jsonl` → `token_count.rate_limits.primary/secondary` (`used_percent`, `window_minutes` 300/10080, `resets_at`) | Aynı dosyalar, `session_meta.cwd`, `originator` | ✅ Kesin % |
| **Claude Code + Claude Desktop (Code sekmesi)** | `~/.claude/projects/**/*.jsonl` içindeki `message.usage` → token toplamı + 5 saatlik blok/sıfırlanma tahmini. Kesin % için: statusline kancası (`rate_limits` alanı) ile `~/.takip/claude-statusline.json` | `~/.claude/sessions/<pid>.json` (pid, cwd, ad, entrypoint) | ⚠️ Token kesin, % statusline'dan |
| **Claude Desktop (sohbet dahil)** | `<config>/Claude/plan-usage-history.json` → `samples[].u.fh` (5 saat %), `u.sd` (7 gün %), `org` | — | ✅ Kesin % (sıfırlanma zamanı yok) |
| **Antigravity Desktop + `agy` CLI** | Çalışan uygulamanın yerel dil sunucusu (`~/.gemini/antigravity/daemon/hub_*.json` → 127.0.0.1 `GetUserStatus`) → model başına `remainingFraction`, `resetTime` | `~/.gemini/antigravity{,-cli}/conversation_summaries.db` | ✅ (uygulama açıkken) |
| **claude.ai web** | Tarayıcı eklentisi | — | ⚠️ Eklenti |
| **ChatGPT web/desktop** | Tarayıcı eklentisi | — | ⚠️ Eklenti |
| **Gemini CLI** | `~/.gemini/tmp/**` logları → günlük istek sayısı (plan kotası günlük) | Aynı | ⚠️ Sayım |
| **OpenCode** | `~/.local/share/opencode/opencode.db` (`session_v2`, `session_message`) veya eski `storage/` JSON'ları → token | Aynı | ✅ Token |

> Not: Sağlayıcıların resmi bir "kalan kota" API'si yok; bu veriler araçların kendi yerel kayıtlarından
> okunur ve araç sürümleri değiştikçe adaptörlerin güncellenmesi gerekebilir. Bu yüzden her adaptör
> toleranslı (bilinmeyen alanı yok sayar) yazılır.

### 2.3 Hesap geçişi

Kimlik bilgilerini dosya üzerine yazmak yerine **profil başına ayrı ayar dizini**:

| Araç | Mekanizma |
|---|---|
| Claude Code | `CLAUDE_CONFIG_DIR=~/.takip/profiles/claude/<ad>` |
| Codex | `CODEX_HOME=~/.takip/profiles/codex/<ad>` |
| Gemini CLI | `GEMINI_CLI_HOME` / ayrı HOME |
| OpenCode | `XDG_DATA_HOME` profil başına |

- Widget'ta "Hesaplar" listesi → tıkla → seçili profille yeni terminal açar, ya da "varsayılanı değiştir"
  (global sembolik bağ/env) seçeneği.
- Her profilin kendi kota penceresi ayrı izlenir (Codex `creator_account_id` ile ayırt edilir).
- Token'lar **asla** senkronlanmaz. Giden veriler: profil adı, kota yüzdeleri, oturum başlığı/klasörü, (isteğe bağlı) hesap e-postası ve planı. Devir paketleri ile uzak sohbet mesajları/yanıtları uçtan uca şifrelidir.
- Telefondan erişim (yerel ağ HTTP sunucusu) varsayılan kapalıdır; eşleştirme anahtarı gerekir ve izin listesindeki işlemlerle sınırlıdır.
- Desktop uygulamaları (Claude Desktop, ChatGPT) kendi oturumunu tutar; onlar için geçiş = uygulamanın
  kendi çıkış/giriş akışı. Widget sadece hangi hesabın açık olduğunu ve kotasını gösterir.
- Birden çok hesabın kullanımının ilgili sağlayıcının kullanım koşullarına uygun olduğundan emin olun.

### 2.4 Cihazlar arası (Supabase)

Tablolar (`supabase/migrations/0001_init.sql`): `devices`, `usage_snapshots`, `sessions`, `handoffs`.
RLS: her satır `user_id = auth.uid()`. Her cihaz yenileme aralığında (varsayılan 30 sn) son durumunu upsert eder,
bu turda yazılmayan satırlarını siler ve tüm cihazları sorgular (Realtime şimdilik kullanılmıyor). Giriş: e-posta ile 6 haneli kod. Widget'ta "Cihazlar" sekmesi: hangi cihaz açık (son görülme < 2 dk), orada hangi
oturumlar çalışıyor, hangi araç/kota.

Gizlilik: sohbet içeriği buluta **gitmez**. Sadece devir paketi, kullanıcı uzaktaki cihaza devretmeyi
seçerse `handoffs` tablosuna (isteğe bağlı şifreli) yazılır.

### 2.5 Devir (handoff)

```
Scheduler (30 sn) ─► kota ≥ eşik (ör. %90)?
      │                    │
      │        mode=manual: sadece rozet
      │        mode=notify: OS bildirimi + "Codex'e devret" butonu
      │        mode=auto:   doğrudan devret
      ▼
HandoffPackage { kaynak araç/oturum, cwd, hedef, son N mesaj, açık görevler,
                 git status/diff özeti, değişen dosyalar }
      ▼
Hedef provider.launch(): cwd'de terminal açar → `codex "<paket>"` / `claude "<paket>"` /
`gemini -i "<paket>"` / `opencode run`; desktop/web hedefte paket panoya kopyalanır + uygulama açılır.
```

Paket `~/.takip/handoffs/<id>.md` olarak da yazılır; hedef araca "bu dosyayı oku ve devam et" denir.
Ayarlar: eşik %, tercih sırası (ör. Claude → Codex → Gemini), mod, hangi araçlar arası izinli.

### 2.6 Yerel depo ve aylık analiz

SQLite tabloları: `usage_snapshots` (araç, hesap, pencere, %, reset, zaman), `token_events`
(araç, model, giriş/çıkış/cache token, cwd, zaman), `sessions`, `handoffs`.

Aylık rapor:
- Araç/model/proje bazında token ve "limit tükenme" sayısı, en yoğun saatler
- Kural tabanlı öneriler: "Haftalık limit her hafta Perşembe bitiyor → ağır işleri Codex'e kaydır",
  "Cache okuma oranı düşük", "Opus kullanımının %X'i kısa sorularda → daha küçük model"
- İsteğe bağlı: istatistik özeti (içerik değil) kullanıcının seçtiği araca (`claude -p` / `codex exec`)
  gönderilip doğal dilde öneri üretilir.

## 3. Klasör yapısı

```
TakipWidget/
  ARCHITECTURE.md
  Cargo.toml                 # workspace
  crates/takip-core/         # provider'lar, model, store, analiz, handoff
    src/bin/takip.rs         # CLI: `takip usage|sessions|report` (test/debug)
  app/                       # Tauri 2 widget
    src/                     # TS arayüz (Vite)
    src-tauri/
  supabase/migrations/
  extension/                 # (Faz 3) tarayıcı eklentisi
```

## 4. Yol haritası

1. **Faz 1** — çekirdek + Codex & Claude Code adaptörleri + SQLite + widget (kota çubukları, oturumlar)
2. **Faz 2** — hesap profilleri, devir (3 mod), bildirimler, Gemini & OpenCode adaptörleri
3. **Faz 3** — Supabase senkron + cihazlar sekmesi, tarayıcı eklentisi (web/desktop sohbet kotaları)
4. **Faz 4** — aylık analiz & öneriler, Claude statusline kancası kurulumu, otomatik başlatma
