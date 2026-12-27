-- Faz 4: cihazlar arası devir.
-- Devir paketi (sohbet içeriği) istemcide, kullanıcının tüm cihazlarında girdiği ortak parola ile
-- XChaCha20-Poly1305 kullanılarak şifrelenir. Sunucu yalnızca şifreli metni görür.

-- Hedef cihazda hangi profillerin (ve komutlarının) olduğunu göstermek için.
alter table public.devices add column if not exists profiles jsonb not null default '[]'::jsonb;

-- 0001'deki taslak tablo hiç kullanılmadı; yeni yapıyla değiştir.
drop table if exists public.handoffs;

create table public.handoffs (
  id              uuid primary key default gen_random_uuid(),
  user_id         uuid not null default auth.uid() references auth.users on delete cascade,
  -- Oturumun bulunduğu cihaz ve hedef cihaz.
  from_device_id  uuid not null,
  to_device_id    uuid not null,
  from_provider   text not null,
  from_profile    text not null,
  session_id      text not null,
  session_title   text,
  to_profile      text not null,
  cwd             text,
  -- requested: hedef cihaz kaynaktan paketi istedi
  -- pending:   paket hazır, hedef cihaz bekliyor
  -- launched / rejected / failed: son durum
  status          text not null check (status in ('requested','pending','launched','rejected','failed')),
  package         text,          -- base64(nonce || şifreli metin); requested iken boş
  error           text,
  created_at      timestamptz not null default now(),
  updated_at      timestamptz not null default now(),
  foreign key (from_device_id, user_id) references public.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references public.devices (id, user_id) on delete cascade
);

create index on public.handoffs (user_id, to_device_id, status);
create index on public.handoffs (user_id, from_device_id, status);

alter table public.handoffs enable row level security;
create policy own_handoffs on public.handoffs for all to authenticated
  using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
revoke all on public.handoffs from anon;
grant select, insert, update, delete on public.handoffs to authenticated;
alter publication supabase_realtime add table public.handoffs;
