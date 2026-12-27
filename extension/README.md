# TakipWidget tarayıcı eklentisi

claude.ai, ChatGPT ve Gemini web sohbetlerini widget'a bağlar:

- **claude.ai** plan kullanımı (5 saatlik / haftalık %): sitenin kendi API'sinden, oturum çerezinizle okunur.
- **ChatGPT / Gemini**: yalnızca açık sohbet sekmeleri (oturum listesi). Kota okunmaz.
- **Devret**: eklenti simgesi → hedef seç → sohbet metni sayfadan çıkarılır ve hedefe gönderilir.
  - Hedef bu cihazdaki bir CLI ise yeni terminalde açılır.
  - Hedef başka bir cihazsa şifreli olarak gönderilir.

Veriler yalnızca bu bilgisayardaki widget'a (`http://127.0.0.1:47821`) gider. Köprü:
- ağdan erişilemez,
- eşleştirme anahtarı ister,
- web sayfası kökenlerinden gelen istekleri reddeder.

## Kurulum

### Chrome / Edge / Brave
1. `chrome://extensions` (Edge: `edge://extensions`) açın.
2. **Geliştirici modu**'nu açın.
3. **Paketlenmemiş öğe yükle** → bu `extension/` klasörünü seçin.

### Firefox
1. `about:debugging#/runtime/this-firefox` açın.
2. **Geçici eklenti yükle** → `extension/manifest.json` dosyasını seçin.

### Eşleştirme
1. Widget → **Ayar** → *Tarayıcı eklentisi* → **Kopyala**.
2. Eklentinin ayarlarına yapıştırın → **Kaydet ve dene** → "Bağlandı" yazmalı.

## Bilinen sınırlar
- Mesajlar sayfanın HTML yapısından çıkarılır. Siteler arayüzünü değiştirirse `content.js` içindeki `SELECTORS` güncellenmelidir. Seçiciler tutmazsa sayfa metni tek parça gönderilir.
- Web sohbeti **hedef** olarak seçildiğinde paket panoya kopyalanır ve yeni sohbet açılır. Yapıştırıp göndermek size kalır.
