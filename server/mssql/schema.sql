-- TakipWidget: kendi Microsoft SQL Server'ınızda (2016+) çalışan şema. Tekrar çalıştırılabilir.
-- Postgres sürümüyle (server/postgres/init.sql) aynı tablolar; "çalışma alanı" kimliği user_id'dir.
-- Veritabanı parolasını bilen herkes tüm satırları görebilir; her kişiye ayrı veritabanı/kullanıcı açın.
-- Devir paketleri ve uzak mesajlar yine uçtan uca şifrelidir.
--   sqlcmd -S sunucu,1433 -U sa -d takip -C -i schema.sql

if object_id(N'dbo.devices', N'U') is null
create table dbo.devices (
  id          uniqueidentifier not null,
  user_id     uniqueidentifier not null,
  name        nvarchar(max) not null,
  os          nvarchar(max),
  app_version nvarchar(max),
  last_seen   datetimeoffset(7) not null default sysutcdatetime(),
  profiles    nvarchar(max) not null default N'[]' check (isjson(profiles) = 1),
  primary key (id),
  unique (id, user_id)
);

if object_id(N'dbo.usage_snapshots', N'U') is null
create table dbo.usage_snapshots (
  device_id    uniqueidentifier not null,
  user_id      uniqueidentifier not null,
  window_key   nvarchar(440) collate Latin1_General_100_BIN2 not null,
  provider     nvarchar(max) not null,
  profile      nvarchar(max) not null,
  account      nvarchar(max),
  kind         nvarchar(max) not null,
  label        nvarchar(max),
  used_percent real,
  tokens_used  bigint,
  resets_at    datetimeoffset(7),
  source       nvarchar(max),
  observed_at  datetimeoffset(7),
  synced_at    datetimeoffset(7) not null default sysutcdatetime(),
  primary key (device_id, window_key),
  foreign key (device_id, user_id) references dbo.devices (id, user_id) on delete cascade
);

if object_id(N'dbo.sessions', N'U') is null
create table dbo.sessions (
  device_id     uniqueidentifier not null,
  user_id       uniqueidentifier not null,
  provider      nvarchar(64) collate Latin1_General_100_BIN2 not null,
  profile       nvarchar(max) not null,
  session_id    nvarchar(300) collate Latin1_General_100_BIN2 not null,
  title         nvarchar(max),
  cwd           nvarchar(max),
  origin        nvarchar(max),
  model         nvarchar(max),
  active        bit not null default 0,
  last_activity datetimeoffset(7),
  synced_at     datetimeoffset(7) not null default sysutcdatetime(),
  primary key (device_id, provider, session_id),
  foreign key (device_id, user_id) references dbo.devices (id, user_id) on delete cascade
);

-- SQL Server iki basamaklı silmeyi aynı tabloda kabul etmez: to_device_id tarafını uygulama siler.
if object_id(N'dbo.handoffs', N'U') is null
create table dbo.handoffs (
  id              uniqueidentifier not null primary key default newid(),
  user_id         uniqueidentifier not null,
  from_device_id  uniqueidentifier not null,
  to_device_id    uniqueidentifier not null,
  from_provider   nvarchar(max) not null,
  from_profile    nvarchar(max) not null,
  session_id      nvarchar(max) not null,
  session_title   nvarchar(max),
  to_profile      nvarchar(max) not null,
  cwd             nvarchar(max),
  status          nvarchar(16) collate Latin1_General_100_BIN2 not null check (status in (N'requested',N'pending',N'launched',N'rejected',N'failed')),
  package         nvarchar(max),
  error           nvarchar(max),
  created_at      datetimeoffset(7) not null default sysutcdatetime(),
  updated_at      datetimeoffset(7) not null default sysutcdatetime(),
  foreign key (from_device_id, user_id) references dbo.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references dbo.devices (id, user_id)
);

if object_id(N'dbo.commands', N'U') is null
create table dbo.commands (
  id              uniqueidentifier not null primary key default newid(),
  user_id         uniqueidentifier not null,
  from_device_id  uniqueidentifier not null,
  to_device_id    uniqueidentifier not null,
  provider        nvarchar(max) not null,
  profile         nvarchar(max) not null,
  session_id      nvarchar(max) not null,
  cwd             nvarchar(max),
  kind            nvarchar(max) not null check (kind in (N'open',N'message')),
  allow_edits     bit not null default 0,
  payload         nvarchar(max),
  status          nvarchar(16) collate Latin1_General_100_BIN2 not null default N'pending' check (status in (N'pending',N'running',N'done',N'failed')),
  result          nvarchar(max),
  error           nvarchar(max),
  created_at      datetimeoffset(7) not null default sysutcdatetime(),
  updated_at      datetimeoffset(7) not null default sysutcdatetime(),
  foreign key (from_device_id, user_id) references dbo.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references dbo.devices (id, user_id)
);

if not exists (select 1 from sys.indexes where name = N'handoffs_to' and object_id = object_id(N'dbo.handoffs'))
  create index handoffs_to on dbo.handoffs (user_id, to_device_id, status);
if not exists (select 1 from sys.indexes where name = N'handoffs_from' and object_id = object_id(N'dbo.handoffs'))
  create index handoffs_from on dbo.handoffs (user_id, from_device_id, status);
if not exists (select 1 from sys.indexes where name = N'commands_to' and object_id = object_id(N'dbo.commands'))
  create index commands_to on dbo.commands (user_id, to_device_id, status);
if not exists (select 1 from sys.indexes where name = N'commands_from' and object_id = object_id(N'dbo.commands'))
  create index commands_from on dbo.commands (user_id, from_device_id, status);
