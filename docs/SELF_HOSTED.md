# Kendi senkron sunucunuz (Postgres, SQL Server ya da MongoDB)

Microsoft SQL Server kullanacaksanız [SQL Server bölümüne](#microsoft-sql-server), MongoDB (Atlas ya da
yerel) kullanacaksanız [MongoDB bölümüne](#mongodb) bakın.

Supabase yerine şirket ağında ya da evde, ortak bir bilgisayarda çalışan bir Postgres veritabanı da
kullanılabilir. Widget bu veritabanına doğrudan bağlanır.

## Kurulum (Docker)

```bash
cd server/postgres
cp .env.example .env        # TAKIP_DB_PASSWORD'u uzun bir parolayla değiştirin
docker compose up -d
```

Şema (`init.sql`) ilk açılışta otomatik kurulur. Docker yoksa herhangi bir Postgres 13+ sunucusunda
`init.sql` dosyasını çalıştırmanız yeterli.

## Widget'ı bağlama

Her bilgisayarda: **Cihaz** sekmesi → **Kendi Postgres sunucum**
- **Bağlantı adresi:** `postgres://takip:<parola>@<sunucu-ip>:5432/takip`
- **Çalışma alanı adı:** tüm cihazlarınızda **aynı** ad (ör. `sinan`). Aynı veritabanını paylaşan
  farklı kişiler farklı ad kullanır; her cihaz yalnızca kendi alanındaki kayıtları görür.
- Ardından **uçtan uca şifreleme parolası** (tüm cihazlarda aynı) girilir.

## Güvenlik notları

- Bağlantı şimdilik TLS'siz. Yalnızca güvendiğiniz yerel ağda ya da VPN üzerinden kullanın.
- Veritabanı parolasını bilen biri cihaz adlarını, kota yüzdelerini ve sohbet başlıklarını/klasörlerini görebilir.
  Sohbet içerikleri (devir paketleri, uzaktan gönderilen mesajlar ve yanıtları) şifreli tutulur.
  Ekipte paylaşılacaksa her kişiye ayrı veritabanı ya da ayrı Postgres kullanıcısı açın.
- Çalışma alanı adı bir parola değildir; ayırma amaçlıdır.
- Widget ayar dosyası (`~/.takip/settings.json`, bağlantı adresini içerir) yalnızca kullanıcı tarafından okunabilir (0600).

## Microsoft SQL Server

SQL Server 2016 ya da üstü (veya Azure SQL) gerekir. Uygulama şemayı kendisi kurmaz;
`server/mssql/schema.sql` bir kez çalıştırılır (tekrar çalıştırmak güvenlidir).

### Docker örneği

```bash
read -rs SA_PASSWORD && export SA_PASSWORD   # en az 8 karakter; büyük, küçük harf, rakam, simge karışık
docker run -d --name takip-mssql --restart unless-stopped \
  -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD="$SA_PASSWORD" \
  -p 1433:1433 -v takip-mssql:/var/opt/mssql \
  mcr.microsoft.com/mssql/server:2022-latest

# Sunucu açılınca (30 sn kadar) veritabanını ve şemayı kurun:
docker cp server/mssql/schema.sql takip-mssql:/tmp/schema.sql
docker exec -e SQLCMDPASSWORD="$SA_PASSWORD" takip-mssql /opt/mssql-tools18/bin/sqlcmd -C -U sa -Q "create database takip"
docker exec -e SQLCMDPASSWORD="$SA_PASSWORD" takip-mssql /opt/mssql-tools18/bin/sqlcmd -C -b -U sa -d takip -i /tmp/schema.sql
```

`ACCEPT_EULA=Y` Microsoft lisans koşullarını kabul etmek demektir. İmaj yalnızca x86-64 içindir
(Apple Silicon'da öykünmeyle çalışır).

`sa` yerine yalnızca bu veritabanına yetkili bir kullanıcı açmanız önerilir:

```sql
create login takip with password = '<uzun-parola>';
use takip;
create user takip for login takip;
grant select, insert, update, delete on schema::dbo to takip;
```

### Widget'ı bağlama

**Cihaz** sekmesi → **SQL Server**: sunucu, port (boşsa 1433), veritabanı, kullanıcı, parola ve
çalışma alanı adı. Yerine ADO biçiminde bağlantı dizesi de yazılabilir:
`Server=tcp:192.168.1.20,1433;Database=takip;User Id=takip;Password=<parola>`

- Bağlantı TLS ile şifrelenir. Docker imajının sertifikası kendinden imzalı olduğu için
  **Sunucu sertifikasına güven** kutusunu işaretleyin (yalnızca güvendiğiniz ağda ya da VPN üzerinden).
- Adlandırılmış örnek (`sunucu\\örnek`) alanlardan desteklenmez; TCP portunu yazın.
- Windows'ta kullanıcı adı boş bırakılırsa tümleşik Windows kimlik doğrulaması kullanılır
  (bağlantı dizesinde `Integrated Security=true`). Bu yol henüz denenmedi.
- Parola / bağlantı dizesi `~/.takip/settings.json` içinde tutulur (Unix'te 0600).

## MongoDB

MongoDB Atlas ya da kendi sunucunuz (4.2 ve üstü hedeflenir; gerçek sunucuyla henüz denenmedi).

- **Atlas:** küme ve veritabanı kullanıcısı açın (yalnız bu veritabanında `readWrite` yeter), cihazların
  IP adresini *Network Access* listesine ekleyin. Adres:
  `mongodb+srv://takip:<parola>@<küme>.mongodb.net`
- **Yerel (Docker):**

```bash
read -rs MONGO_PASSWORD && export MONGO_PASSWORD
docker run -d --name takip-mongo --restart unless-stopped \
  -e MONGO_INITDB_ROOT_USERNAME=takip -e MONGO_INITDB_ROOT_PASSWORD="$MONGO_PASSWORD" \
  -p 27017:27017 -v takip-mongo:/data/db mongo:8
```

  Adres: `mongodb://takip:<parola>@<sunucu-ip>:27017/?authSource=admin`

**Cihaz** sekmesi → **MongoDB**: bağlantı URI'si, veritabanı adı (boşsa `takip`) ve çalışma alanı adı.
**Şemayı kur** beş koleksiyonu (`devices`, `usage_snapshots`, `sessions`, `handoffs`, `commands`) ve
`user_id` + anahtar alanlarına benzersiz indeksleri oluşturur; bir kez çalıştırın.

- Parolada `@ : / ?` gibi karakterler varsa URI'de yüzde kodlaması kullanın (`@` → `%40`).
- Atlas bağlantısı TLS'lidir. Yerel örnek TLS'sizdir; yalnız güvendiğiniz ağda ya da VPN üzerinden kullanın.
- URI `~/.takip/settings.json` içinde tutulur (Unix'te 0600).
