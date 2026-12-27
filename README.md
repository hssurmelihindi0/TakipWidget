# TakipWidget

Birden fazla AI aracının 5 saatlik / haftalık kotalarını, oturumlarını ve hesaplarını tek bir masaüstü
widget'ında gösterir. Mimari için: [ARCHITECTURE.md](ARCHITECTURE.md).

## Çalıştırma

```bash
# Widget (geliştirme modu)
cd app && npm install && npx tauri dev

# Çekirdeği tek başına denemek için CLI
cargo run --release -p takip-core --bin takip -- usage      # kotalar
cargo run --release -p takip-core --bin takip -- sessions   # oturumlar
cargo run --release -p takip-core --bin takip -- collect    # SQLite'a yaz
cargo run --release -p takip-core --bin takip -- report     # aylık analiz

# Dağıtım paketi (.dmg / .msi / .AppImage — her işletim sisteminde kendi üzerinde derlenir)
cd app && npx tauri build
```

Yerel veriler: `~/.takip/` (`takip.db`, `settings.json`). `TAKIP_HOME` ile değiştirilebilir.

## Durum

| Özellik | Durum |
|---|---|
| Codex CLI/Desktop kota % + sıfırlanma | ✅ |
| Claude Code: kesin % (Claude Desktop `plan-usage-history.json`), 5 saatlik blok, canlı oturumlar | ✅ |
| Antigravity Desktop/CLI: model grubu başına kota % (uygulama açıkken), oturumlar, sohbet metni | ✅ |
| OpenCode (yeni SQLite ve eski JSON formatı) | ✅ token + oturum (plan kotası yok) |
| Gemini CLI (günlük istek sayısı; % için limit Ayarlar'dan) | ⚠️ yazıldı, bu makinede veri yok |
| Hesap profilleri (ayrı ayar dizini + terminalde açma) | ✅ (Antigravity hariç) |
| Devir: manuel / bildirim + tek tık / otomatik; Markdown devir paketi | ✅ |
| SQLite geçmiş + aylık rapor + öneriler | ✅ |
| Cihazlar arası senkron (Supabase, e-posta kodu ile giriş, Cihaz sekmesi) — kurulum: [docs/SUPABASE.md](docs/SUPABASE.md) | ✅ (sahte sunucuyla test edildi) |
| Başka cihaza devir (uçtan uca şifreli), tarayıcı eklentisi (claude.ai / ChatGPT / Gemini web) | ✅ Faz 4 |
| Hesap e-posta/plan bilgileri, kendi Postgres sunucusu, Sohbetler sayfası (aç / yaz), kullanılmamış kota uyarısı, telefondan erişim | ✅ Faz 5 |

Hata ayıklama komutları: `takip profiles`, `takip package <profil> <oturum> [hedef]` (devir paketini
başlatmadan yazdırır), `takip term-test [profil]` (terminal başlatmayı zararsız komutla dener),
`takip sync-login <e-posta>`, `takip sync-verify <e-posta> <kod>`, `takip sync` (gönder + çek).

## Faz 4 hata ayıklama komutları

```bash
takip set-key <parola>                                    # uçtan uca şifreleme anahtarı
takip remote-send <profil> <oturum> <cihaz-id> <hedef-profil>
takip remote-request <kaynak-cihaz-id> <oturum> <hedef-profil>
takip inbox      # gelen paketleri çözer ve gösterir (başlatmaz)
takip fulfill    # benden istenen paketleri hazırlayıp gönderir
takip accept <devir-id>
```

Tarayıcı eklentisi kurulumu: [extension/README.md](extension/README.md).

## Faz 5

- **Hesap bilgileri:** e-posta, ad, plan, organizasyon, giriş türü. Kaynaklar:
  - Claude Code: `.claude.json` → `oauthAccount`.
  - Gemini CLI: `google_accounts.json`.
  - Antigravity: yerel servis.
  - Codex: oturum kayıtlarından plan ve hesap kimliği. E-posta okunmaz, çünkü yalnızca giriş anahtarı dosyasında duruyor; Hesap sekmesinden not olarak yazılabilir.
- **Senkron arka ucu:** Supabase, kendi Postgres sunucunuz, Microsoft SQL Server ya da MongoDB ([docs/SELF_HOSTED.md](docs/SELF_HOSTED.md)). MongoDB için Atlas (`mongodb+srv://…`) ya da yerel sunucu (`mongodb://127.0.0.1:27017`) adresi girip bir kez **Şemayı kur** deyin.
- **Sohbet sekmesi:** tüm cihazlardaki sohbetler.
  - **Aç:** terminalde kaldığı yerden devam eder; web sohbeti tarayıcıda açılır. Başka cihazdaki sohbet o cihazda açılır.
  - **Yaz:** araç arka planda bir tur çalışır (`claude -p --resume`, `codex exec resume`, `agy -p --conversation`, `opencode run --session`, `gemini --resume -p`). Yanıt widget'a gelir.
    - "Dosya değişikliğine izin ver" kapalıyken araçlar kendi güvenli varsayılanıyla çalışır.
    - Başka cihaza giden mesaj ve yanıt uçtan uca şifrelidir.
    - Web sohbetlerinde mesajı tarayıcı eklentisi yazıp gönderir.
- **Kullanılmamış kota uyarısı:** Ayar sekmesinde 5 saatlik ve haftalık pencereler için "sıfırlanmaya X kala, en az %Y kaldıysa".
- **Telefondan erişim:** Ayar → "Telefondan erişim" → aç → QR'ı okut.
  - Aynı ağdaki telefonda kota, sohbet, devir ve hesap ekranları çalışır.
  - Ayarlar ve senkron bilgileri telefondan değiştirilemez.

```bash
takip chat-remote <cihaz-id> <oturum-id> open|message [metin]   # uzak sohbete komut
takip cmd-run       # bana gelen komutları çalıştır
takip cmd-results   # gönderdiğim komutların yanıtları
```
