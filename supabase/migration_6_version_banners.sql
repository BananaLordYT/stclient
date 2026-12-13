-- =====================================================================
-- Migration 6: banners per Minecraft version (shown on instance cards and the Home hero).
--
-- REVIEW BEFORE RUNNING. Run AFTER migration 5b. ADDITIVE: one new table, two functions,
-- purge_candidates is replaced (REPLACES) so banner images are never cleaned up.
-- Runs as one transaction: if anything fails, nothing changes.
--
-- Matching (done in the launcher): an instance uses the entry of its own release line
-- (the first two numbers, e.g. 1.21 or 26.2) with the highest version that is not newer than
-- the instance. 1.21.4 -> "1.21"; 1.21.11 -> "1.21.11"; 1.8.9 -> "1.8". No entry -> generated banner.
-- =====================================================================
begin;

create table if not exists public.version_banners (
  version    text primary key check (version ~ '^[0-9]+(\.[0-9]+){1,2}$'),
  title      text not null check (char_length(title) between 1 and 60),
  file_id    uuid references public.file_objects(id) on delete set null,
  updated_by uuid references public.profiles(id) on delete set null,
  updated_at timestamptz not null default now()
);
alter table public.version_banners enable row level security;
-- everyone (offline accounts included) can read; nobody writes directly, only through the functions below
drop policy if exists version_banners_read on public.version_banners;
create policy version_banners_read on public.version_banners for select to anon, authenticated using (true);

-- Create or update an entry. Admins and the owner only. A new image must be a verified banner upload.
create or replace function public.admin_set_version_banner(ver text, name text, file uuid default null)
returns void language plpgsql security definer set search_path = public as $$
declare f public.file_objects; aname text; existed boolean;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if file is not null then
    select * into f from file_objects where id = file;
    if f.id is null or f.status <> 'ready' or f.purpose <> 'banner' then raise exception 'the banner image is not a verified upload'; end if;
  end if;
  select exists(select 1 from version_banners where version = ver) into existed;
  insert into version_banners (version, title, file_id, updated_by, updated_at)
  values (ver, name, file, auth.uid(), now())
  on conflict (version) do update
    set title = excluded.title,
        file_id = coalesce(excluded.file_id, version_banners.file_id),
        updated_by = excluded.updated_by, updated_at = now();
  select username into aname from profiles where id = auth.uid();
  insert into moderation_logs (actor_id, actor_name, action, target, summary, details)
  values (auth.uid(), aname, 'version_banner', ver,
          coalesce(aname, '?') || case when existed then ' changed' else ' added' end || ' the ' || name || ' (' || ver || ') version banner',
          jsonb_build_object('version', ver, 'title', name, 'new_image', file is not null));
end $$;

create or replace function public.admin_delete_version_banner(ver text)
returns void language plpgsql security definer set search_path = public as $$
declare aname text; t text;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  delete from version_banners where version = ver returning title into t;
  if t is null then return; end if;
  select username into aname from profiles where id = auth.uid();
  insert into moderation_logs (actor_id, actor_name, action, target, summary, details)
  values (auth.uid(), aname, 'version_banner_deleted', ver,
          coalesce(aname, '?') || ' removed the ' || t || ' (' || ver || ') version banner', jsonb_build_object('version', ver, 'title', t));
end $$;

revoke execute on function public.admin_set_version_banner(text, text, uuid) from public, anon;
revoke execute on function public.admin_delete_version_banner(text) from public, anon;
grant execute on function public.admin_set_version_banner(text, text, uuid) to authenticated;
grant execute on function public.admin_delete_version_banner(text) to authenticated;

-- REPLACES purge_candidates: version banner images are in use too.
create or replace function public.purge_candidates() returns table (id uuid, object_key text)
language sql stable security definer set search_path = public as $$
  select f.id, f.object_key from file_objects f
   where (f.delete_after is not null and f.delete_after <= now())
      or (f.status = 'pending' and f.created_at < now() - interval '2 hours')
      or (f.status = 'rejected' and f.created_at < now() - interval '1 day')
      or (f.status = 'ready' and f.completed_at < now() - interval '1 day'
          and not exists (select 1 from uploads u where u.file_id = f.id or u.thumbnail_id = f.id)
          and not exists (select 1 from library_instances l
                           where l.file_id = f.id or l.thumbnail_id = f.id or l.banner_id = f.id or f.id = any(l.part_ids))
          and not exists (select 1 from profiles p where p.avatar_id = f.id or p.banner_id = f.id)
          and not exists (select 1 from version_banners v where v.file_id = f.id))
   limit 200
$$;

-- The current update names, without images: upload them in Admin -> Version banners.
insert into public.version_banners (version, title) values
  ('26.3',    'Wilderness Bound'),
  ('26.2',    'Chaos Cubed'),
  ('26.1',    'Chase the Skies'),
  ('1.21.11', 'Mounts of Mayhem'),
  ('1.21',    'Tricky Trials'),
  ('1.20',    'Trails & Tales'),
  ('1.19',    'The Wild Update'),
  ('1.18',    'Caves & Cliffs: Part II'),
  ('1.17',    'Caves & Cliffs: Part I'),
  ('1.16',    'Nether Update'),
  ('1.12',    'World of Color'),
  ('1.8',     'The Bountiful Update')
on conflict (version) do nothing;

commit;
