-- =====================================================================
-- Migration 4: Cloudflare R2 file storage (metadata stays in Supabase).
--
-- REVIEW BEFORE RUNNING. Nothing here has been executed for you.
-- This file is ADDITIVE: it creates new tables/columns/functions and replaces
-- a few existing policies, triggers, functions and views (each is marked).
-- It does NOT delete any rows, files or buckets. Existing uploads keep
-- working through the legacy Supabase Storage path.
-- Run AFTER schema.sql, migration_2 and migration_3. Runs as one transaction.
-- =====================================================================
begin;

-- ---------------------------------------------------------------------
-- 1. file_objects: one row per object stored in R2 (NEW)
--    The launcher never writes here; only the Edge Functions (service role).
-- ---------------------------------------------------------------------
create table public.file_objects (
  id uuid primary key default gen_random_uuid(),
  owner_id uuid references public.profiles(id) on delete set null,
  purpose text not null check (purpose in ('mod','modpack','resourcepack','shader','library','thumbnail','screenshot')),
  object_key text not null unique,
  filename text not null check (char_length(filename) between 1 and 100),
  declared_size bigint not null check (declared_size between 1 and 52428800),   -- 50 MB
  size bigint check (size between 1 and 52428800),                              -- measured by the server
  sha256 text check (sha256 ~ '^[0-9a-f]{64}$'),
  status text not null default 'pending' check (status in ('pending','ready','rejected')),
  reject_reason text,
  created_at timestamptz not null default now(),
  completed_at timestamptz,
  delete_after timestamptz                                                       -- R2 object is purged after this
);
create index file_objects_owner_idx on public.file_objects (owner_id, created_at desc);
create index file_objects_purge_idx on public.file_objects (status, created_at);

alter table public.file_objects enable row level security;
revoke all on public.file_objects from anon, authenticated;
-- object_key is deliberately NOT readable by clients
grant select (id, owner_id, purpose, filename, size, sha256, status, reject_reason, created_at, completed_at)
  on public.file_objects to authenticated;
create policy files_owner_read on public.file_objects for select to authenticated using (owner_id = auth.uid());
create policy files_staff_read on public.file_objects for select to authenticated using (has_perm('manage_uploads'));
-- no insert/update/delete policies: only the service role (Edge Functions) can write.

-- ---------------------------------------------------------------------
-- 2. Link uploads and library entries to R2 files (NEW COLUMNS)
-- ---------------------------------------------------------------------
alter table public.uploads
  add column file_id uuid references public.file_objects(id) on delete set null,
  add column thumbnail_id uuid references public.file_objects(id) on delete set null,
  alter column file_path drop not null;            -- legacy Supabase Storage path becomes optional
create unique index uploads_file_id_key on public.uploads (file_id) where file_id is not null;
-- a published upload must have a file (R2 or legacy). Prevents broken entries.
alter table public.uploads add constraint uploads_has_file
  check (status <> 'published' or file_id is not null or file_path is not null);

alter table public.library_instances
  add column file_id uuid references public.file_objects(id) on delete set null,       -- optional instance overrides ZIP
  add column thumbnail_id uuid references public.file_objects(id) on delete set null;
create unique index library_file_id_key on public.library_instances (file_id) where file_id is not null;

-- ---------------------------------------------------------------------
-- 3. A row can only reference a file that is verified, ready, owned by the
--    creator and of the right type (NEW). Size/hash are copied from the
--    server-measured values, never from the client.
-- ---------------------------------------------------------------------
create or replace function public.validate_upload_files() returns trigger
language plpgsql security definer set search_path = public as $$
declare f public.file_objects;
begin
  if new.file_id is not null and (tg_op = 'INSERT' or new.file_id is distinct from old.file_id) then
    select * into f from file_objects where id = new.file_id;
    if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.creator_id or f.purpose <> new.kind then
      raise exception 'the uploaded file is missing, not verified, or does not match this entry';
    end if;
    new.file_size := f.size;
    new.sha256 := f.sha256;
  end if;
  if new.thumbnail_id is not null and (tg_op = 'INSERT' or new.thumbnail_id is distinct from old.thumbnail_id) then
    select * into f from file_objects where id = new.thumbnail_id;
    if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.creator_id or f.purpose <> 'thumbnail' then
      raise exception 'the thumbnail is missing, not verified, or not yours';
    end if;
  end if;
  return new;
end $$;
create trigger validate_upload_files before insert or update on public.uploads
  for each row execute function public.validate_upload_files();

create or replace function public.validate_library_files() returns trigger
language plpgsql security definer set search_path = public as $$
declare f public.file_objects;
begin
  if new.file_id is not null and (tg_op = 'INSERT' or new.file_id is distinct from old.file_id) then
    select * into f from file_objects where id = new.file_id;
    if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.creator_id or f.purpose <> 'library' then
      raise exception 'the uploaded file is missing, not verified, or does not match this entry';
    end if;
  end if;
  if new.thumbnail_id is not null and (tg_op = 'INSERT' or new.thumbnail_id is distinct from old.thumbnail_id) then
    select * into f from file_objects where id = new.thumbnail_id;
    if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.creator_id or f.purpose <> 'thumbnail' then
      raise exception 'the thumbnail is missing, not verified, or not yours';
    end if;
  end if;
  return new;
end $$;
create trigger validate_library_files before insert or update on public.library_instances
  for each row execute function public.validate_library_files();

-- REPLACES existing protect_upload / protect_library: also lock file_id for non-staff
create or replace function public.protect_upload() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_uploads') then
    new.creator_id := old.creator_id;
    new.status := old.status;
    new.downloads := old.downloads;
    new.file_path := old.file_path;
    new.file_id := old.file_id;
    new.file_size := old.file_size;
    new.sha256 := old.sha256;
  end if;
  return new;
end $$;

create or replace function public.protect_library() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_uploads') then
    new.creator_id := old.creator_id;
    new.status := old.status;
    new.downloads := old.downloads;
    new.file_id := old.file_id;
  end if;
  return new;
end $$;

-- ---------------------------------------------------------------------
-- 4. Deleting an entry (or a user) schedules its R2 objects for deletion (NEW).
--    The DB is the source of truth; the cleanup Edge Function removes the bytes,
--    and retries if R2 is temporarily unavailable.
-- ---------------------------------------------------------------------
create or replace function public.release_files() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  update file_objects set delete_after = now()
   where id in (old.file_id, old.thumbnail_id) and (delete_after is null or delete_after > now());
  return old;
end $$;
create trigger uploads_release_files after delete on public.uploads for each row execute function public.release_files();
create trigger library_release_files after delete on public.library_instances for each row execute function public.release_files();

create or replace function public.release_user_files() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  update file_objects set delete_after = now() where owner_id = old.id and (delete_after is null or delete_after > now());
  return old;
end $$;
create trigger profiles_release_files before delete on public.profiles for each row execute function public.release_user_files();

-- REPLACES existing admin_remove_*: removal hides the entry immediately and keeps the
-- file for 7 days (evidence / appeals), then it is purged.
create or replace function public.admin_remove_upload(upload uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_uploads') then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update uploads set status = 'removed' where id = upload;
  update file_objects set delete_after = coalesce(delete_after, now() + interval '7 days')
   where id in (select unnest(array[file_id, thumbnail_id]) from uploads where id = upload);
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'remove_upload', upload::text, jsonb_build_object('reason', why));
end $$;

create or replace function public.admin_remove_library(lib uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_uploads') then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances set status = 'removed' where id = lib;
  update file_objects set delete_after = coalesce(delete_after, now() + interval '7 days')
   where id in (select unnest(array[file_id, thumbnail_id]) from library_instances where id = lib);
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'remove_library', lib::text, jsonb_build_object('reason', why));
end $$;

-- ---------------------------------------------------------------------
-- 5. Inserting entries now REQUIRES an R2 file for uploads (REPLACES policy)
--    Old clients that uploaded straight to Supabase Storage stop working: intended.
-- ---------------------------------------------------------------------
drop policy uploads_insert on public.uploads;
create policy uploads_insert on public.uploads for insert to authenticated
  with check (creator_id = auth.uid() and is_creator() and not is_banned() and file_id is not null);

-- ---------------------------------------------------------------------
-- 6. Download counters: only the Edge Functions may increment them (CHANGE).
--    Before, anyone could call these RPCs and fake download numbers.
-- ---------------------------------------------------------------------
revoke execute on function public.increment_download(uuid) from public, anon, authenticated;
revoke execute on function public.increment_library_download(uuid) from public, anon, authenticated;
grant execute on function public.increment_download(uuid) to service_role;
grant execute on function public.increment_library_download(uuid) to service_role;

-- ---------------------------------------------------------------------
-- 7. Views: append file_id / thumbnail_id (REPLACES views; columns only added at the end)
-- ---------------------------------------------------------------------
create or replace view public.uploads_view with (security_invoker = true) as
select u.id, u.kind, u.title, u.description, u.version, u.mc_versions, u.loaders, u.downloads,
       u.file_size, u.file_path, u.sha256, u.created_at, u.creator_id,
       p.username as creator_name,
       (select count(*) from upload_likes l where l.upload_id = u.id) as likes,
       (select round(avg(stars)::numeric, 2) from upload_ratings r where r.upload_id = u.id) as rating,
       (select count(*) from upload_comments c where c.upload_id = u.id) as comments,
       u.file_id, u.thumbnail_id
from uploads u join profiles p on p.id = u.creator_id
where u.status = 'published';

create or replace view public.library_view with (security_invoker = true) as
select l.id, l.name, l.description, l.mc_version, l.loader, l.loader_version, l.mods, l.downloads, l.created_at,
       l.creator_id, p.username as creator_name, r.name as role_name, r.color as role_color, (r.id is not null) as official,
       l.file_id, l.thumbnail_id
from library_instances l
join profiles p on p.id = l.creator_id
left join roles r on r.id = p.role_id
where l.status = 'published';

-- ---------------------------------------------------------------------
-- 8. What the cleanup Edge Function should purge from R2 (NEW, service role only)
--    - rows past delete_after
--    - uploads that never completed (pending > 2 h)
--    - rejected rows older than a day
--    - verified files nobody linked within a day (upload succeeded, entry creation failed)
-- ---------------------------------------------------------------------
create or replace function public.purge_candidates() returns table (id uuid, object_key text)
language sql stable security definer set search_path = public as $$
  select f.id, f.object_key from file_objects f
   where (f.delete_after is not null and f.delete_after <= now())
      or (f.status = 'pending' and f.created_at < now() - interval '2 hours')
      or (f.status = 'rejected' and f.created_at < now() - interval '1 day')
      or (f.status = 'ready' and f.completed_at < now() - interval '1 day'
          and not exists (select 1 from uploads u where u.file_id = f.id or u.thumbnail_id = f.id)
          and not exists (select 1 from library_instances l where l.file_id = f.id or l.thumbnail_id = f.id))
   limit 200
$$;
revoke execute on function public.purge_candidates() from public, anon, authenticated;
grant execute on function public.purge_candidates() to service_role;

commit;

-- =====================================================================
-- OPTIONAL, LATER: run these ONLY after you have tested R2 uploads and approved.
-- =====================================================================
-- (a) Close the old direct-to-Supabase-Storage upload path (bypasses the 50 MB / type checks).
--     Existing files stay downloadable; only NEW direct uploads are blocked.
--
-- drop policy if exists uploads_files_write on storage.objects;
-- drop policy if exists uploads_files_delete on storage.objects;
--
-- (b) Schedule the cleanup function every 30 minutes. Enable the pg_cron and pg_net
--     extensions first (Dashboard -> Database -> Extensions), then replace the
--     placeholders. Alternatively use the Dashboard's Cron UI.
--
-- select cron.schedule('stclient-file-cleanup', '*/30 * * * *', $$
--   select net.http_post(
--     url := 'https://YOUR-PROJECT-REF.supabase.co/functions/v1/file-cleanup',
--     headers := jsonb_build_object('x-cleanup-secret', 'YOUR-CLEANUP-SECRET', 'Content-Type', 'application/json'),
--     body := '{}'::jsonb);
-- $$);
--
-- ROLLBACK (only if nothing has been uploaded through R2 yet):
--   drop the triggers/functions/columns/table created above and restore the old policies from schema.sql.
