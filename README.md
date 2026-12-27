<div align="center">

<img src="app/src-tauri/icons/128x128@2x.png" width="96" alt="TakipWidget simgesi">

# TakipWidget

**Yapay zekâ araçlarınızın kotalarını, oturumlarını ve hesaplarını tek bir masaüstü widget'ında izleyin.**

Claude Code · Codex · Antigravity · Gemini CLI · OpenCode · claude.ai / ChatGPT / Gemini web

[![Kurulum dosyaları](https://github.com/hssurmelihindi0/TakipWidget/actions/workflows/release.yml/badge.svg)](https://github.com/hssurmelihindi0/TakipWidget/actions/workflows/release.yml)
![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-blue)
![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8DB)
![Rust](https://img.shields.io/badge/Rust-çekirdek-orange)

</div>

---

## Neden?

Birden çok yapay zekâ aracı kullanıyorsanız "hangi hesapta ne kadar kota kaldı, 5 saatlik pencere ne zaman sıfırlanıyor, şu sohbet hangi bilgisayardaydı?" sorularının cevabı farklı uygulamalara dağılmış durumda. TakipWidget hepsini masaüstünün köşesinde duran küçük bir pencerede toplar; kota bitmek üzereyken işi başka bir araca ya da hesaba **devretmenizi** de kolaylaştırır.

## Özellikler

| | |
|---|---|
| 📊 **Kotalar** | 5 saatlik ve haftalık pencereler, yüzde ve sıfırlanma zamanı. Claude Code, Codex, Antigravity (model grubu başına), Gemini CLI (günlük istek), OpenCode (token). |
| 💬 **Sohbetler** | Tüm araçlardaki ve tüm cihazlardaki sohbetler tek listede. **Aç** ile terminalde kaldığı yerden devam edin, **Yaz** ile widget'tan mesaj gönderin. |
| 🔁 **Devir** | Kota biterken oturumu başka bir araca/hesaba taşıyan Markdown devir paketi: elle, bildirimle tek tık ya da otomatik. |
| 👤 **Hesap profilleri** | Aynı araç için birden çok hesap; her biri kendi ayar dizininde, terminalde tek tıkla açılır. |
| 💰 **Maliyet tahmini** | Token kullanımından yaklaşık API maliyeti. |
| 📈 **Geçmiş ve rapor** | Yerel SQLite geçmişi, aylık analiz ve kullanım önerileri. |
| 🔔 **Kullanılmamış kota uyarısı** | "Sıfırlanmaya X kala hâlâ %Y kaldıysa haber ver." |
| ☁️ **Cihazlar arası senkron** | Supabase, kendi Postgres'iniz, Microsoft SQL Server veya MongoDB. Sohbet ve devir içerikleri **uçtan uca şifreli**. |
| 📱 **Telefondan erişim** | QR kodu okutun; aynı ağdaki telefondan kota, sohbet ve devir ekranları. |
| 🧩 **Tarayıcı eklentisi** | claude.ai, ChatGPT ve Gemini web sohbetlerini de listeye katar. |

## Kurulum

Hazır kurulum dosyaları [**Releases**](https://github.com/hssurmelihindi0/TakipWidget/releases) sayfasında:

| Sistem | Dosya |
|---|---|
| macOS (Intel + Apple Silicon) | `.dmg` |
| Windows | `.msi` veya `-setup.exe` |
| Linux | `.AppImage`, `.deb` veya `.rpm` |

> [!NOTE]
> Kurulum dosyaları henüz imzasızdır.
> **macOS:** ilk açılışta uygulamaya sağ tıklayıp **Aç** deyin; olmazsa `xattr -cr /Applications/TakipWidget.app`.
> **Windows:** SmartScreen uyarısında **Ek bilgi → Yine de çalıştır**.

### Kaynaktan derleme

Gerekenler: [Rust](https://rustup.rs) (stable), Node.js 18+ ve [Tauri'nin sistem gereksinimleri](https://tauri.app/start/prerequisites/).

```bash
git clone https://github.com/hssurmelihindi0/TakipWidget.git
cd TakipWidget/app
npm install
npx tauri dev      # geliştirme modu
npx tauri build    # kendi sisteminiz için kurulum dosyası
```

Her sistemin kurulum dosyası kendi üzerinde derlenir. Üçünü birden üretmek için [Kurulum dosyaları](.github/workflows/release.yml) iş akışını Actions sekmesinden çalıştırın ya da `v*` etiketi gönderin.

## Senkron kurulumu

Senkron isteğe bağlıdır; kapalıyken her şey yerelde kalır.

| Arka uç | Rehber |
|---|---|
| Supabase (e-posta koduyla giriş) | [docs/SUPABASE.md](docs/SUPABASE.md) |
| Postgres · SQL Server · MongoDB | [docs/SELF_HOSTED.md](docs/SELF_HOSTED.md) |

Ayar sekmesinde arka ucu seçip bağlantı bilgilerini girin, **Bağlantıyı dene**, ardından bir kez **Şemayı kur** deyin.

## Veriler ve gizlilik

- Yerel veriler `~/.takip/` altında (`takip.db`, `settings.json`); `TAKIP_HOME` ile değiştirilebilir.
- Araçların kimlik dosyalarındaki giriş anahtarları okunmaz ve hiçbir yere gönderilmez.
- Senkronda sohbet ve devir içerikleri cihazınızda belirlediğiniz parolayla şifrelenir; sunucu yalnızca şifreli veriyi görür.
- Telefondan erişimde ayarlar ve senkron bilgileri değiştirilemez.

## Mimari

```
crates/takip-core   Rust çekirdek: sağlayıcılar, SQLite, senkron, devir, şifreleme + `takip` CLI
app/                Tauri 2 masaüstü uygulaması (vanilla TypeScript arayüz)
extension/          Tarayıcı eklentisi (claude.ai / ChatGPT / Gemini web)
server/             Kendi sunucunuz için Postgres (Docker) ve SQL Server şemaları
supabase/           Supabase göç dosyaları
```

Ayrıntılar: [ARCHITECTURE.md](ARCHITECTURE.md).

<details>
<summary><b>Komut satırı (<code>takip</code>) ve hata ayıklama komutları</b></summary>

```bash
cargo run --release -p takip-core --bin takip -- <komut>
```

| Komut | Ne yapar |
|---|---|
| `usage` · `sessions` | Kotaları / oturumları yazdırır |
| `collect` · `report` | SQLite'a yazar / aylık analiz |
| `profiles` | Hesap profilleri |
| `package <profil> <oturum> [hedef]` | Devir paketini başlatmadan yazdırır |
| `term-test [profil]` | Terminal başlatmayı zararsız komutla dener |
| `sync-login <e-posta>` · `sync-verify <e-posta> <kod>` · `sync` | Supabase girişi ve senkron |
| `set-key <parola>` | Uçtan uca şifreleme anahtarı |
| `remote-send <profil> <oturum> <cihaz-id> <hedef-profil>` | Başka cihaza devir gönderir |
| `remote-request <kaynak-cihaz-id> <oturum> <hedef-profil>` | Başka cihazdan devir ister |
| `inbox` · `fulfill` · `accept <devir-id>` | Gelen devirler |
| `chat-remote <cihaz-id> <oturum-id> open\|message [metin]` | Uzak sohbete komut |
| `cmd-run` · `cmd-results` | Gelen komutları çalıştırır / yanıtları gösterir |

</details>

<details>
<summary><b>Sağlayıcı ayrıntıları</b></summary>

| Araç | Ne okunur | Durum |
|---|---|---|
| Claude Code | Kesin % (Claude Desktop kullanım geçmişi), 5 saatlik blok, canlı oturumlar, `.claude.json` hesap bilgisi | ✅ |
| Codex CLI / Desktop | Kota % ve sıfırlanma, oturum kayıtlarından plan ve hesap kimliği | ✅ |
| Antigravity | Model grubu başına kota (uygulama açıkken), oturumlar, sohbet metni | ✅ |
| OpenCode | Token ve oturumlar (yeni SQLite ve eski JSON biçimi) | ✅ plan kotası yok |
| Gemini CLI | Günlük istek sayısı; % için limit Ayarlar'dan | ⚠️ sınırlı test |
| Web (eklenti) | claude.ai, ChatGPT, Gemini sohbetleri | ✅ |

</details>

## Katkı

Hata bildirimleri ve öneriler için [Issues](https://github.com/hssurmelihindi0/TakipWidget/issues) açabilirsiniz. Değişiklik göndermeden önce:

```bash
cargo test --release -p takip-core
cd app && npx tsc --noEmit
```
