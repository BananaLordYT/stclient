-- =====================================================================
-- Migration 5b (part 2 of 2): reports, Library, People, Social, system settings.
-- Run right AFTER migration_5a_platform.sql. ADDITIVE, one transaction.
-- =====================================================================
begin;

-- ---------------------------------------------------------------------
-- 7. Reports: moderators handle reports and may delete REPORTED content only.
-- ---------------------------------------------------------------------
alter table public.reports drop constraint if exists reports_target_type_check;
alter table public.reports add constraint reports_target_type_check check (target_type in ('upload','user','comment','library'));

create or replace function public.has_open_report(ttype text, tid text) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from reports where target_type = ttype and target_id = tid and status = 'open')
$$;

-- REPLACES admin_remove_upload / admin_remove_library: admins any; moderators only reported items.
create or replace function public.admin_remove_upload(upload uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid; t text;
begin
  if not (is_admin() or (has_perm('manage_reports') and has_open_report('upload', upload::text))) then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update uploads set status = 'removed' where id = upload returning creator_id, title into owner, t;
  update file_objects set delete_after = coalesce(delete_after, now() + interval '7 days')
   where id in (select unnest(array[file_id, thumbnail_id]) from uploads where id = upload);
  perform write_log('creation_deleted', owner, t, jsonb_build_object('reason', why, 'kind', 'upload', 'id', upload));
end $$;

create or replace function public.admin_remove_library(lib uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid; t text;
begin
  if not (is_admin() or (has_perm('manage_reports') and has_open_report('library', lib::text))) then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances set status = 'removed' where id = lib returning creator_id, name into owner, t;
  update file_objects set delete_after = coalesce(delete_after, now() + interval '7 days')
   where id in (select unnest(array[file_id, thumbnail_id, banner_id] || coalesce(part_ids, '{}'::uuid[])) from library_instances where id = lib);
  perform write_log('creation_deleted', owner, t, jsonb_build_object('reason', why, 'kind', 'library', 'id', lib));
end $$;

-- REPLACES admin_resolve_report: also logged with the shared writer.
create or replace function public.admin_resolve_report(report uuid, resolution text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_reports') then raise exception 'forbidden'; end if;
  if resolution not in ('resolved','dismissed') then raise exception 'bad resolution'; end if;
  update reports set status = resolution, handled_by = auth.uid() where id = report;
  perform write_log('resolve_report', null, report::text, jsonb_build_object('resolution', resolution));
end $$;

-- Reports enriched with what they point at (for the Reports screen).
create or replace function public.staff_reports() returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not has_perm('manage_reports') then raise exception 'forbidden'; end if;
  return coalesce((select jsonb_agg(x order by x->>'created_at') from (
    select jsonb_build_object('id', r.id, 'target_type', r.target_type, 'target_id', r.target_id, 'reason', r.reason,
             'created_at', r.created_at, 'reporter', rp.username,
             'target_name', case r.target_type
                when 'library' then (select name from library_instances where id::text = r.target_id)
                when 'upload' then (select title from uploads where id::text = r.target_id)
                when 'user' then (select username from profiles where id::text = r.target_id) end,
             'creator_id', case r.target_type
                when 'library' then (select creator_id from library_instances where id::text = r.target_id)
                when 'upload' then (select creator_id from uploads where id::text = r.target_id)
                when 'user' then r.target_id::uuid end,
             'creator_name', case r.target_type
                when 'library' then (select p.username from library_instances l join profiles p on p.id = l.creator_id where l.id::text = r.target_id)
                when 'upload' then (select p.username from uploads u join profiles p on p.id = u.creator_id where u.id::text = r.target_id)
                when 'user' then (select username from profiles where id::text = r.target_id) end) as x
      from reports r join profiles rp on rp.id = r.reporter_id
     where r.status = 'open') t), '[]'::jsonb);
end $$;

-- ---------------------------------------------------------------------
-- 8. Library: complete instances (files split into verified ZIP parts in B2),
--    banners (image or solid colour), every loader, edits and deletes by staff.
-- ---------------------------------------------------------------------
alter table public.library_instances drop constraint if exists library_instances_loader_check;
alter table public.library_instances add constraint library_instances_loader_check
  check (loader is null or loader in ('fabric','quilt','forge','neoforge'));
alter table public.library_instances
  add column if not exists part_ids uuid[] not null default '{}' check (array_length(part_ids, 1) is null or array_length(part_ids, 1) <= 40),
  add column if not exists banner_id uuid references public.file_objects(id) on delete set null,
  add column if not exists banner_color text check (banner_color is null or banner_color ~ '^#[0-9a-fA-F]{6}$'),
  add column if not exists total_size bigint;

-- extend the B2 file purposes: instance parts, banners, avatars
alter table public.file_objects drop constraint if exists file_objects_purpose_check;
alter table public.file_objects add constraint file_objects_purpose_check
  check (purpose in ('mod','modpack','resourcepack','shader','library','thumbnail','screenshot','instance','banner','avatar'));

-- REPLACES validate_library_files: also checks every instance part and the banner.
create or replace function public.validate_library_files() returns trigger
language plpgsql security definer set search_path = public as $$
declare f public.file_objects; pid uuid;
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
  if new.banner_id is not null and (tg_op = 'INSERT' or new.banner_id is distinct from old.banner_id) then
    select * into f from file_objects where id = new.banner_id;
    -- staff may set a banner they uploaded themselves on someone else's entry
    if f.id is null or f.status <> 'ready' or f.purpose <> 'banner'
       or (f.owner_id is distinct from new.creator_id and not is_admin()) then
      raise exception 'the banner is missing, not verified, or not yours';
    end if;
  end if;
  if tg_op = 'INSERT' or new.part_ids is distinct from old.part_ids then
    new.total_size := 0;
    foreach pid in array new.part_ids loop
      select * into f from file_objects where id = pid;
      if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.creator_id or f.purpose <> 'instance' then
        raise exception 'an instance file part is missing, not verified, or not yours';
      end if;
      new.total_size := new.total_size + coalesce(f.size, 0);
    end loop;
  end if;
  return new;
end $$;

-- REPLACES protect_library: non-staff cannot swap the verified files either.
create or replace function public.protect_library() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_uploads') then
    new.creator_id := old.creator_id;
    new.status := old.status;
    new.downloads := old.downloads;
    new.file_id := old.file_id;
    new.part_ids := old.part_ids;
  end if;
  return new;
end $$;

-- REPLACES release_files (library): release parts and banner too.
create or replace function public.release_library_files() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  update file_objects set delete_after = now()
   where id = any(array[old.file_id, old.thumbnail_id, old.banner_id] || coalesce(old.part_ids, '{}'::uuid[]))
     and (delete_after is null or delete_after > now());
  return old;
end $$;
drop trigger if exists library_release_files on public.library_instances;
create trigger library_release_files after delete on public.library_instances for each row execute function public.release_library_files();

-- REPLACES lib_insert: suspended creators cannot publish (is_creator is false while suspended).
drop policy if exists lib_insert on public.library_instances;
create policy lib_insert on public.library_instances for insert to authenticated
  with check (creator_id = auth.uid() and (is_creator() or has_perm('manage_uploads')) and not is_banned());

-- Uploads become public immediately and are logged as community activity.
create or replace function public.log_library_upload() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  perform write_log('uploaded', new.creator_id, new.name, jsonb_build_object('kind', 'library', 'id', new.id));
  return new;
end $$;
drop trigger if exists log_library_upload on public.library_instances;
create trigger log_library_upload after insert on public.library_instances for each row execute function public.log_library_upload();

create or replace function public.log_upload() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  perform write_log('uploaded', new.creator_id, new.title, jsonb_build_object('kind', new.kind, 'id', new.id));
  return new;
end $$;
drop trigger if exists log_upload on public.uploads;
create trigger log_upload after insert on public.uploads for each row execute function public.log_upload();

create or replace function public.admin_edit_library(lib uuid, new_name text, new_desc text, new_mc text, new_loader text,
                                                    new_banner_color text default null, new_banner_id uuid default null) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances
     set name = new_name, description = new_desc, mc_version = new_mc, loader = nullif(new_loader, 'vanilla'),
         banner_color = coalesce(new_banner_color, banner_color), banner_id = coalesce(new_banner_id, banner_id)
   where id = lib returning creator_id into owner;
  if owner is null then raise exception 'creation not found'; end if;
  perform write_log('creation_edited', owner, new_name, jsonb_build_object('id', lib));
end $$;

create or replace function public.admin_edit_upload(upload uuid, new_title text, new_desc text, new_mc text[], new_loaders text[]) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update uploads set title = new_title, description = new_desc, mc_versions = new_mc, loaders = new_loaders
   where id = upload returning creator_id into owner;
  if owner is null then raise exception 'creation not found'; end if;
  perform write_log('creation_edited', owner, new_title, jsonb_build_object('id', upload));
end $$;

-- Hard delete (files are released for purge by the trigger above).
create or replace function public.admin_delete_creation(kind text, cid uuid) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid; t text;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if kind = 'library' then
    delete from library_instances where id = cid returning creator_id, name into owner, t;
  elsif kind = 'upload' then
    delete from uploads where id = cid returning creator_id, title into owner, t;
  else raise exception 'unknown creation type'; end if;
  if owner is null then raise exception 'creation not found'; end if;
  perform write_log('creation_deleted', owner, t, jsonb_build_object('kind', kind, 'id', cid, 'hard', true));
end $$;

-- REPLACES library_view: banner + parts (columns appended at the end).
create or replace view public.library_view with (security_invoker = true) as
select l.id, l.name, l.description, l.mc_version, l.loader, l.loader_version, l.mods, l.downloads, l.created_at,
       l.creator_id, p.username as creator_name, r.name as role_name, r.color as role_color, (r.id is not null) as official,
       l.file_id, l.thumbnail_id,
       l.banner_id, l.banner_color, coalesce(array_length(l.part_ids, 1), 0) as part_count, l.total_size
from library_instances l
join profiles p on p.id = l.creator_id
left join roles r on r.id = p.role_id
where l.status = 'published';

-- REPLACES purge_candidates: unlinked check also covers parts, banners and avatars.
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
          and not exists (select 1 from profiles p where p.avatar_id = f.id or p.banner_id = f.id))
   limit 200
$$;

-- ---------------------------------------------------------------------
-- 9. People: full profile for staff, username suggestions, activity history.
-- ---------------------------------------------------------------------
create or replace function public.admin_people_suggest(q text) returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  return coalesce((select jsonb_agg(jsonb_build_object('id', id, 'username', username)) from (
    select id, username from profiles
     where username ilike regexp_replace(coalesce(q, ''), '[^A-Za-z0-9_]', '', 'g') || '%'
     order by length(username), username limit 10) t), '[]'::jsonb);
end $$;

create or replace function public.admin_person(target uuid) returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  return jsonb_build_object(
    'profile', (select to_jsonb(p) from profiles p where p.id = target),
    'role', (select to_jsonb(r) from profiles p join roles r on r.id = p.role_id where p.id = target),
    'ban', (select to_jsonb(b) from bans b where b.user_id = target),
    'device_banned', exists (select 1 from device_bans where source_user = target),
    'devices', (select count(*) from user_devices where user_id = target),
    'standing', (select to_jsonb(s) from creator_standing s where s.user_id = target),
    'library', coalesce((select jsonb_agg(jsonb_build_object('id', id, 'name', name, 'description', description,
                 'mc_version', mc_version, 'loader', loader, 'status', status, 'downloads', downloads, 'banner_color', banner_color,
                 'created_at', created_at) order by created_at desc) from library_instances where creator_id = target), '[]'::jsonb),
    'uploads', coalesce((select jsonb_agg(jsonb_build_object('id', id, 'title', title, 'description', description, 'kind', kind,
                 'mc_versions', mc_versions, 'loaders', loaders, 'status', status, 'downloads', downloads,
                 'created_at', created_at) order by created_at desc) from uploads where creator_id = target), '[]'::jsonb),
    'reports_against', (select count(*) from reports where target_type = 'user' and target_id = target::text),
    'logs', coalesce((select jsonb_agg(to_jsonb(l) order by l.created_at desc) from
                 (select id, action, summary, actor_name, created_at, details from moderation_logs
                   where subject_id = target or actor_id = target order by created_at desc limit 200) l), '[]'::jsonb)
  );
end $$;

create or replace function public.admin_dashboard() returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not has_perm('manage_reports') then raise exception 'forbidden'; end if;
  return jsonb_build_object(
    'users', (select count(*) from profiles),
    'online', (select count(*) from profiles where status <> 'offline' and last_seen > now() - interval '6 minutes'),
    'creators', (select count(*) from profiles where is_creator),
    'library', (select count(*) from library_instances where status = 'published'),
    'open_reports', (select count(*) from reports where status = 'open'),
    'pending_applications', (select count(*) from creator_applications where status = 'pending'),
    'bans', (select count(*) from bans where until is null or until > now()),
    'new_users_7d', (select count(*) from profiles where created_at > now() - interval '7 days'));
end $$;

-- ---------------------------------------------------------------------
-- 10. Social: unread messages and pending request counts; message notifications.
-- ---------------------------------------------------------------------
alter table public.conversation_members add column if not exists last_read_at timestamptz not null default now();
create policy members_update_own on public.conversation_members for update to authenticated
  using (user_id = auth.uid()) with check (user_id = auth.uid());

create or replace function public.mark_conversation_read(cid uuid) returns void
language sql security definer set search_path = public as $$
  update conversation_members set last_read_at = now() where conversation_id = cid and user_id = auth.uid()
$$;

create or replace function public.social_counts() returns jsonb
language sql stable security definer set search_path = public as $$
  select jsonb_build_object(
    'unread_messages', (select count(*) from messages m join conversation_members cm
                          on cm.conversation_id = m.conversation_id and cm.user_id = auth.uid()
                        where m.sender_id <> auth.uid() and m.created_at > cm.last_read_at),
    'pending_requests', (select count(*) from friendships where addressee = auth.uid() and status = 'pending'),
    'unread_notifications', (select count(*) from notifications where user_id = auth.uid() and not read),
    'kicked_at', (select kicked_at from profiles where id = auth.uid()),
    'banned', is_banned())
$$;

create or replace function public.notify_message() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  insert into notifications (user_id, kind, data)
  select cm.user_id, 'message', jsonb_build_object('from', new.sender_id, 'conversation', new.conversation_id)
    from conversation_members cm where cm.conversation_id = new.conversation_id and cm.user_id <> new.sender_id;
  return new;
end $$;
drop trigger if exists after_message on public.messages;
create trigger after_message after insert on public.messages for each row execute function public.notify_message();

-- Public profile (what any signed-in user may see).
create or replace function public.public_profile(uname text) returns jsonb
language sql stable security definer set search_path = public as $$
  select jsonb_build_object('id', p.id, 'username', p.username, 'about', p.about, 'custom_status', p.custom_status,
           'status', p.status, 'activity', p.activity, 'last_seen', p.last_seen, 'created_at', p.created_at,
           'avatar_id', p.avatar_id, 'banner_id', p.banner_id, 'is_creator', p.is_creator,
           'role', (select jsonb_build_object('name', r.name, 'color', r.color) from roles r where r.id = p.role_id),
           'creations', coalesce((select jsonb_agg(jsonb_build_object('id', l.id, 'name', l.name, 'mc_version', l.mc_version,
                        'loader', l.loader, 'downloads', l.downloads)) from library_instances l
                        where l.creator_id = p.id and l.status = 'published'), '[]'::jsonb))
    from profiles p where lower(p.username) = lower(uname)
$$;

-- ---------------------------------------------------------------------
-- 11. System settings (owner-only write; announcements are public).
-- ---------------------------------------------------------------------
create table if not exists public.system_settings (
  key text primary key check (key ~ '^[a-z_]{2,40}$'),
  value jsonb not null,
  updated_by uuid references public.profiles(id) on delete set null,
  updated_at timestamptz not null default now()
);
alter table public.system_settings enable row level security;
create policy sys_read on public.system_settings for select to anon, authenticated using (true);
create policy sys_write on public.system_settings for all to authenticated using (is_owner()) with check (is_owner());
insert into public.system_settings (key, value) values
  ('announcement', '""'::jsonb),
  ('registration_open', 'true'::jsonb),
  ('library_uploads_open', 'true'::jsonb)
on conflict (key) do nothing;

commit;

-- =====================================================================
-- AFTER RUNNING: make yourself Owner (replace the username), once:
--   update public.profiles set role_id = (select id from public.roles where name = 'Owner')
--    where lower(username) = lower('YOUR_USERNAME');
-- Then deploy the Edge Functions (see supabase/functions/README.md).
-- =====================================================================
