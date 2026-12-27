-- TakipWidget: kendi sunucunuzda (ör. şirket ağında Docker ile) çalışan Postgres şeması.
-- Supabase sürümüyle aynı tablolar; giriş/RLS yerine "çalışma alanı" kimliği (user_id) kullanılır.
-- Uygulama her sorguda kendi user_id'sine göre filtreler. Veritabanı parolasını bilen herkes tüm
-- satırları görebilir; bu yüzden her kişiye ayrı veritabanı/kullanıcı açın. Sohbet içerikleri
-- (devir paketleri, komut mesajları) yine de uçtan uca şifrelidir.

create table if not exists public.devices (
  id          uuid not null,
  user_id     uuid not null,
  name        text not null,
  os          text,
  app_version text,
  last_seen   timestamptz not null default now(),
  profiles    jsonb not null default '[]'::jsonb,
  primary key (id),
  unique (id, user_id)
);

create table if not exists public.usage_snapshots (
  device_id    uuid not null,
  user_id      uuid not null,
  window_key   text not null,
  provider     text not null,
  profile      text not null,
  account      text,
  kind         text not null,
  label        text,
  used_percent real,
  tokens_used  bigint,
  resets_at    timestamptz,
  source       text,
  observed_at  timestamptz,
  synced_at    timestamptz not null default now(),
  primary key (device_id, window_key),
  foreign key (device_id, user_id) references public.devices (id, user_id) on delete cascade
);

create table if not exists public.sessions (
  device_id     uuid not null,
  user_id       uuid not null,
  provider      text not null,
  profile       text not null,
  session_id    text not null,
  title         text,
  cwd           text,
  origin        text,
  model         text,
  active        boolean not null default false,
  last_activity timestamptz,
  synced_at     timestamptz not null default now(),
  primary key (device_id, provider, session_id),
  foreign key (device_id, user_id) references public.devices (id, user_id) on delete cascade
);

create table if not exists public.handoffs (
  id              uuid primary key default gen_random_uuid(),
  user_id         uuid not null,
  from_device_id  uuid not null,
  to_device_id    uuid not null,
  from_provider   text not null,
  from_profile    text not null,
  session_id      text not null,
  session_title   text,
  to_profile      text not null,
  cwd             text,
  status          text not null check (status in ('requested','pending','launched','rejected','failed')),
  package         text,
  error           text,
  created_at      timestamptz not null default now(),
  updated_at      timestamptz not null default now(),
  foreign key (from_device_id, user_id) references public.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references public.devices (id, user_id) on delete cascade
);
create index if not exists handoffs_to on public.handoffs (user_id, to_device_id, status);
create index if not exists handoffs_from on public.handoffs (user_id, from_device_id, status);

create table if not exists public.commands (
  id              uuid primary key default gen_random_uuid(),
  user_id         uuid not null,
  from_device_id  uuid not null,
  to_device_id    uuid not null,
  provider        text not null,
  profile         text not null,
  session_id      text not null,
  cwd             text,
  kind            text not null check (kind in ('open','message')),
  allow_edits     boolean not null default false,
  payload         text,
  status          text not null default 'pending' check (status in ('pending','running','done','failed')),
  result          text,
  error           text,
  created_at      timestamptz not null default now(),
  updated_at      timestamptz not null default now(),
  foreign key (from_device_id, user_id) references public.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references public.devices (id, user_id) on delete cascade
);
create index if not exists commands_to on public.commands (user_id, to_device_id, status);
create index if not exists commands_from on public.commands (user_id, from_device_id, status);
