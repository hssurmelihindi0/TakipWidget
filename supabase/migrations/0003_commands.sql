-- Sohbetlere başka cihazdan komut: "aç" (sohbeti o cihazda aç) ve "mesaj" (sohbete mesaj yaz, yanıtı getir).
-- Mesaj ve yanıt metni istemcide uçtan uca şifrelenir (devir paketleriyle aynı anahtar).

create table public.commands (
  id              uuid primary key default gen_random_uuid(),
  user_id         uuid not null default auth.uid() references auth.users on delete cascade,
  from_device_id  uuid not null,
  to_device_id    uuid not null,
  provider        text not null,
  profile         text not null,
  session_id      text not null,
  cwd             text,
  kind            text not null check (kind in ('open','message')),
  allow_edits     boolean not null default false,
  payload         text,          -- şifreli mesaj (kind = message)
  status          text not null default 'pending' check (status in ('pending','running','done','failed')),
  result          text,          -- şifreli yanıt
  error           text,
  created_at      timestamptz not null default now(),
  updated_at      timestamptz not null default now(),
  foreign key (from_device_id, user_id) references public.devices (id, user_id) on delete cascade,
  foreign key (to_device_id, user_id)   references public.devices (id, user_id) on delete cascade
);

create index on public.commands (user_id, to_device_id, status);
create index on public.commands (user_id, from_device_id, status);

alter table public.commands enable row level security;
create policy own_commands on public.commands for all to authenticated
  using ((select auth.uid()) = user_id) with check ((select auth.uid()) = user_id);
revoke all on public.commands from anon;
grant select, insert, update, delete on public.commands to authenticated;
alter publication supabase_realtime add table public.commands;
