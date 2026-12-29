-- Migration 11: the website's own download counter. GitHub's numbers include launcher updates (they are the
-- same files), so the website counts its download buttons instead. Starts at 10. Safe to run more than once
-- (running it again does not reset the counter).
begin;

create table if not exists public.site_counters (
  name text primary key,
  value bigint not null default 0
);
-- only the functions below can read or change it
alter table public.site_counters enable row level security;
revoke all on public.site_counters from anon, authenticated;
insert into public.site_counters (name, value) values ('downloads', 10) on conflict (name) do nothing;

-- one more download from the website
create or replace function public.count_download() returns void
language sql volatile security definer set search_path = public as $$
  update site_counters set value = value + 1 where name = 'downloads'
$$;
revoke all on function public.count_download() from public;
grant execute on function public.count_download() to anon, authenticated;

create or replace function public.public_stats() returns jsonb
language sql stable security definer set search_path = public as $$
  select jsonb_build_object(
    'online', (select count(*) from profiles where status <> 'offline' and last_seen > now() - interval '6 minutes'),
    'playing', (select count(*) from profiles where status = 'playing' and last_seen > now() - interval '6 minutes'),
    'accounts', (select count(*) from profiles),
    'library', (select count(*) from library_instances where status = 'published'),
    'downloads', (select value from site_counters where name = 'downloads')
  )
$$;
grant execute on function public.public_stats() to anon, authenticated;

commit;
