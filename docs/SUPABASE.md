# Cihazlar arası senkron — Supabase kurulumu

Tek seferlik (~5 dk). Bütün bilgisayarlar aynı projeye ve aynı e-postaya bağlanır.

1. **Proje oluştur:** <https://supabase.com/dashboard> → New project (ücretsiz katman yeterli).
2. **Şemayı kur:** SQL Editor → `supabase/migrations/0001_init.sql` dosyasının içeriğini yapıştır → Run.
   Ardından aynı şekilde sırayla `0002_handoffs.sql` (cihazlar arası devir) ve `0003_commands.sql`
   (başka cihazdaki sohbete mesaj / aç komutu).
   (Supabase CLI kullanıyorsan: `supabase link` ve ardından `supabase db push`.)
3. **E-posta kodunu aç:** Authentication → Emails → *Magic Link* şablonuna kodu ekle, ör.:
   ```html
   <h2>TakipWidget giriş kodu</h2>
   <p>Kodunuz: <strong>{{ .Token }}</strong></p>
   ```
   Widget bağlantıya tıklamayı değil, bu 6 haneli kodu kullanır. Varsayılan şablonda sadece bağlantı olduğu için bu adım gerekli.
   Authentication → Sign In / Providers → Email açık olmalı.
4. **Anahtarları al:** Project Settings → API Keys → proje adresi (`https://xxxx.supabase.co`) ve
   *publishable* (veya eski adıyla *anon*) anahtar. **`service_role` / secret anahtarı kullanma.**
5. **Widget'ta:** Cihaz sekmesi → adres + anahtar → Bağla → e-posta → Kod gönder → gelen kodu gir.
   Diğer bilgisayarlarda aynı adımları aynı e-postayla tekrarla.

## Ne gider, ne gitmez

| Buluta gider | Gitmez |
|---|---|
| Cihaz adı, işletim sistemi, son görülme | Giriş bilgileri / token'lar |
| Kota yüzdeleri, token toplamları, sıfırlanma zamanı | Sohbet içerikleri |
| Oturum başlığı, çalışma klasörü, araç, etkinlik zamanı | Devir paketlerinin açık metni (paketler parolanızdan türetilen anahtarla şifreli gider) |

Satır düzeyi güvenlik (RLS): her kullanıcı yalnızca kendi satırlarını okur/yazar; anonim erişim kapalı.
Bulutta geçmiş tutulmaz — her cihaz sadece son durumunu yazar. Geçmiş ve aylık analiz yerel `~/.takip/takip.db`'de.

Giriş oturumu `~/.takip/sync-session.json` dosyasında (yalnızca kullanıcı okuyabilir, 0600) tutulur.
Bir cihaz 2 dakikadan uzun süredir senkron yapmadıysa "kapalı" görünür.

## Cihazlar arası devir ve şifreleme

- Cihaz sekmesinde bir kez **uçtan uca şifreleme parolası** girilir; her cihazda **aynı** parola olmalı.
  Parola kaydedilmez; ondan Argon2id ile türetilen anahtar `~/.takip/sync-key` (0600) dosyasında tutulur.
- Paketler XChaCha20-Poly1305 ile şifrelenip `handoffs.package` sütununa yazılır; Supabase içeriği okuyamaz.
- **Gönder:** Oturum sekmesinde hedef listesinde diğer açık cihazların araçları görünür.
- **İste:** Cihaz sekmesinde diğer cihazın oturumunda "Buraya devret". Kaynak cihaz bir sonraki yenilemede paketi hazırlar.
- Hedef cihazda moda göre: *otomatik* hemen başlatır; *uyar* / *manuel* modunda "Gelen devir" kartı çıkar (Başlat / Reddet).
- Parola unutulursa: Cihaz sekmesinden çıkış yapıp yeniden girin ve tüm cihazlarda yeni parolayı girin. Eski paketler açılamaz.

> Supabase yerine şirket ağında kendi Postgres sunucunuzu kullanmak için: [SELF_HOSTED.md](SELF_HOSTED.md).
