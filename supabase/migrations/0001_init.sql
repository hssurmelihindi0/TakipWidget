-- TakipWidget cihazlar arası senkron şeması.
-- Kimlik bilgisi ve sohbet içeriği buraya YAZILMAZ; sadece durum metaverisi
-- (kota yüzdeleri, oturum başlığı / klasörü / etkinlik zamanı).
-- Bulutta geçmiş tutulmaz: her cihaz kendi son durumunu yazar; geçmiş yerel SQLite'tadır.

create table public.devices (
  id          uuid primary key,                       -- istemcide üretilir (~/.takip/device.json)
  user_id     uuid not null default auth.uid() references auth.users on delete cascade,
  name        text not null,
  os          text,
  app_version text,
  last_seen   timestamptz not null default now(),
  unique (id, user_id)
);

create table public.usage_snapshots (
  device_id    uuid not null,
  user_id      uuid not null default auth.uid() references auth.users on delete cascade,
  window_key   text not null,                         -- profil|hesap|pencere|etiket
  provider     text not null,
  profile      text not null,
  account      text,
  kind         text not null,                         -- five_hour | weekly | daily | other
  label        text,
  used_percent real,
  tokens_used  bigint,
  resets_at    timestamptz,
  source       text,
  observed_at  timestamptz not null,
  synced_at    timestamptz not null,
  primary key (device_id, window_key),
  foreign key (device_id, user_id) references public.devices (id, user_id) on delete cascade
);

create table public.sessions (
  device_id     uuid not null,
  user_id       uuid not null default auth.uid() references auth.users on delete cascade,
  provider      text not null,
  profile       text not null,
  session_id    text not null,
  title         text,
  cwd           text,
  origin        text,
  model         text,
  active        boolean not null default false,
  last_activity timestamptz,
  synced_at     timestamptz not null,
  primary key (device_id, provider, session_id),
  foreign key (device_id, user_id) references public.devices (id, user_id) on delete cascade
);

-- Faz 4: başka cihaza devir.
create table public.handoffs (
  id             uuid primary key default gen_random_uuid(),
  user_id        uuid not null default auth.uid() references auth.users on delete cascade,
  from_device_id uuid references public.devices on delete set null,
  to_device_id   uuid references public.devices on delete set null,
  from_provider  text not null,
  to_provider    text not null,
  package        text not null,          -- istemci tarafında şifrelenmiş devir paketi
  status         text not null default 'pending',  -- pending | accepted | done
  created_at     timestamptz not null default now()
);

create index on public.devices (user_id);
create index on public.usage_snapshots (user_id);
create index on public.sessions (user_id);
create index on public.handoffs (user_id, status);

alter table public.devices         enable row level security;
alter table public.usage_snapshots enable row level security;
alter table public.sessions        enable row level security;
alter table public.handoffs        enable row level security;

create policy own_devices  on public.devices         for all to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy own_usage    on public.usage_snapshots for all to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy own_sessions on public.sessions        for all to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
create policy own_handoffs on public.handoffs        for all to authenticated using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);

-- Anonim erişim yok.
revoke all on public.devices, public.usage_snapshots, public.sessions, public.handoffs from anon;
grant select, insert, update, delete on public.devices, public.usage_snapshots, public.sessions, public.handoffs to authenticated;

-- İsteğe bağlı canlı yayın (widget şimdilik yenileme aralığında sorgular).
alter publication supabase_realtime add table public.devices, public.usage_snapshots, public.sessions, public.handoffs;
