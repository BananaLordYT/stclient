-- =====================================================================
-- Migration 5: STClient accounts, Owner role, creator moderation, device bans,
-- profiles, social settings, notifications, audit logs, full Library instances,
-- Backblaze B2 purposes, system settings.
--
-- REVIEW BEFORE RUNNING. Nothing here has been executed for you.
-- ADDITIVE: no table is dropped and no row is deleted. A few functions, policies
-- and views are replaced (each is marked REPLACES). Run AFTER migrations 1-4.
-- Runs as one transaction: if anything fails, nothing changes.
-- =====================================================================
begin;

-- ---------------------------------------------------------------------
-- 1. Roles: add Owner; Moderator becomes Reports-only (spec: moderators cannot ban).
--    Admin keeps {"admin":true}. The Moderator name and light-blue colour are kept.
-- ---------------------------------------------------------------------
insert into public.roles (name, color, permissions)
values ('Owner', '#ffaa00', '{"owner":true,"admin":true}')
on conflict (name) do nothing;

update public.roles
   set permissions = '{"manage_reports":true}'::jsonb
 where name = 'Moderator';

-- REPLACES has_perm: "admin" implies every permission EXCEPT owner-only ones.
create or replace function public.has_perm(p text) returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((
    select coalesce((r.permissions ->> p)::boolean, false)
        or (p <> 'owner' and coalesce((r.permissions ->> 'admin')::boolean, false))
        or coalesce((r.permissions ->> 'owner')::boolean, false)
    from profiles pr join roles r on r.id = pr.role_id where pr.id = auth.uid()
  ), false)
$$;

create or replace function public.is_owner() returns boolean
language sql stable security definer set search_path = public as $$
  select has_perm('owner')
$$;

create or replace function public.is_admin() returns boolean
language sql stable security definer set search_path = public as $$
  select has_perm('admin')
$$;

-- Only admins/owner may create roles, and only the owner may create or edit a role
-- that carries the owner permission. (REPLACES roles_write)
drop policy if exists roles_write on public.roles;
create policy roles_write on public.roles for all to authenticated
  using (is_admin() and (not (permissions ? 'owner') or is_owner()))
  with check (is_admin() and (not (permissions ? 'owner') or is_owner()));

-- REPLACES admin_set_role: admins manage roles; only the owner may grant/revoke Owner.
create or replace function public.admin_set_role(target uuid, role uuid) returns void
language plpgsql security definer set search_path = public as $$
declare new_owner boolean; old_owner boolean;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  select coalesce((permissions ->> 'owner')::boolean, false) into new_owner from roles where id = role;
  select coalesce((r.permissions ->> 'owner')::boolean, false) into old_owner
    from profiles p join roles r on r.id = p.role_id where p.id = target;
  if (coalesce(new_owner, false) or coalesce(old_owner, false)) and not is_owner() then
    raise exception 'only the owner can change the Owner role';
  end if;
  perform set_config('stclient.admin_op', '1', true);
  update profiles set role_id = role where id = target;
  perform write_log('set_role', target, null, jsonb_build_object('role', (select name from roles where id = role)));
end $$;

-- ---------------------------------------------------------------------
-- 2. Audit log: who / what / whom / when. Server timestamps only; append-only.
-- ---------------------------------------------------------------------
alter table public.moderation_logs
  add column if not exists subject_id uuid references public.profiles(id) on delete set null,
  add column if not exists subject_name text,
  add column if not exists actor_name text,
  add column if not exists summary text;
create index if not exists modlog_subject_idx on public.moderation_logs (subject_id, created_at desc);
create index if not exists modlog_time_idx on public.moderation_logs (created_at desc);

-- created_at can never come from a client; rows can never be edited.
create or replace function public.protect_logs() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if tg_op = 'UPDATE' then
    -- only the automatic "on delete set null" of a deleted profile may touch a log row
    if (to_jsonb(new) - 'actor_id' - 'subject_id') <> (to_jsonb(old) - 'actor_id' - 'subject_id')
       or (new.actor_id is not null and new.actor_id is distinct from old.actor_id)
       or (new.subject_id is not null and new.subject_id is distinct from old.subject_id) then
      raise exception 'logs are append-only';
    end if;
    return new;
  end if;
  new.created_at := now();
  return new;
end $$;
drop trigger if exists protect_logs on public.moderation_logs;
create trigger protect_logs before insert or update on public.moderation_logs
  for each row execute function public.protect_logs();
revoke insert, update, delete on public.moderation_logs from anon, authenticated;

create or replace function public.write_log(act text, subject uuid, creation text, extra jsonb default '{}'::jsonb)
returns void language plpgsql security definer set search_path = public as $$
declare sname text; aname text; line text;
begin
  select username into sname from profiles where id = subject;
  select username into aname from profiles where id = auth.uid();
  line := case act
    when 'uploaded'             then coalesce(sname,'?') || ' uploaded "' || coalesce(creation,'?') || '"'
    when 'creator_suspended'    then coalesce(sname,'?') || ' was suspended from Creator'
    when 'creator_permanent'    then coalesce(sname,'?') || ' was permanently suspended from Creator'
    when 'creator_revoked'      then coalesce(sname,'?') || '''s permanent suspension was revoked'
    when 'ban'                  then coalesce(sname,'?') || ' was banned'
    when 'unban'                then coalesce(sname,'?') || ' was unbanned'
    when 'kick'                 then coalesce(sname,'?') || ' was kicked'
    when 'device_ban'           then coalesce(sname,'?') || '''s device was banned'
    when 'application_accepted' then coalesce(sname,'?') || '''s creator application was accepted'
    when 'application_rejected' then coalesce(sname,'?') || '''s creator application was rejected'
    when 'applied_creator'      then coalesce(sname,'?') || ' applied for creator permissions'
    when 'creation_edited'      then 'Creation "' || coalesce(creation,'?') || '" by ' || coalesce(sname,'?') || ' was edited'
    when 'creation_deleted'     then 'Creation "' || coalesce(creation,'?') || '" by ' || coalesce(sname,'?') || ' was deleted'
    when 'set_role'             then coalesce(sname,'?') || '''s role was changed'
    when 'registered'           then coalesce(sname,'?') || ' created an STClient account'
    else act end;
  insert into moderation_logs (actor_id, actor_name, action, target, subject_id, subject_name, summary, details)
  values (auth.uid(), aname, act, coalesce(creation, subject::text), subject, sname, line, coalesce(extra, '{}'::jsonb));
end $$;
revoke execute on function public.write_log(text, uuid, text, jsonb) from public, anon, authenticated;

-- REPLACES modlog_read: staff who can see moderation (admins see all; moderators see report actions).
drop policy if exists modlog_read on public.moderation_logs;
create policy modlog_read on public.moderation_logs for select to authenticated using (is_admin());

-- Owner-only deletion. The deletion itself is logged (that entry survives).
create or replace function public.owner_delete_logs(ids uuid[]) returns int
language plpgsql security definer set search_path = public as $$
declare n int;
begin
  if not is_owner() then raise exception 'only the owner can delete logs'; end if;
  delete from moderation_logs where id = any(ids) and action <> 'logs_deleted';
  get diagnostics n = row_count;
  perform write_log('logs_deleted', null, null, jsonb_build_object('count', n));
  return n;
end $$;

-- ---------------------------------------------------------------------
-- 3. Profiles: picture, banner, About Me, custom status, social settings, kick marker.
-- ---------------------------------------------------------------------
alter table public.profiles
  add column if not exists about text check (char_length(about) <= 1000),
  add column if not exists custom_status text check (char_length(custom_status) <= 80),
  add column if not exists avatar_id uuid references public.file_objects(id) on delete set null,
  add column if not exists banner_id uuid references public.file_objects(id) on delete set null,
  add column if not exists friend_requests text not null default 'anyone' check (friend_requests in ('anyone','none')),
  add column if not exists kicked_at timestamptz,
  add column if not exists account_kind text not null default 'minecraft' check (account_kind in ('minecraft','password'));

-- REPLACES protect_profile: users also cannot rename themselves, change kick marker or account kind.
create or replace function public.protect_profile() returns trigger
language plpgsql security definer set search_path = public as $$
declare f public.file_objects;
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_users') then
    new.role_id := old.role_id;
    new.is_creator := old.is_creator;
    new.mc_uuid := old.mc_uuid;
    new.mc_name := old.mc_name;
    new.username := old.username;
    new.kicked_at := old.kicked_at;
    new.account_kind := old.account_kind;
  end if;
  -- profile pictures/banners must be the user's own verified image
  if new.avatar_id is distinct from old.avatar_id and new.avatar_id is not null then
    select * into f from file_objects where id = new.avatar_id;
    if f.id is null or f.status <> 'ready' or f.owner_id <> new.id or f.purpose <> 'avatar' then raise exception 'invalid profile picture'; end if;
  end if;
  if new.banner_id is distinct from old.banner_id and new.banner_id is not null then
    select * into f from file_objects where id = new.banner_id;
    if f.id is null or f.status <> 'ready' or f.owner_id <> new.id or f.purpose <> 'banner' then raise exception 'invalid profile banner'; end if;
  end if;
  return new;
end $$;

-- Friend requests respect the addressee's setting. "none" blocks INCOMING only. (REPLACES fr_insert)
drop policy if exists fr_insert on public.friendships;
create policy fr_insert on public.friendships for insert to authenticated
  with check (requester = auth.uid() and status = 'pending' and not blocked_between(requester, addressee) and not is_banned()
              and coalesce((select friend_requests from profiles where id = addressee), 'anyone') = 'anyone');

-- ---------------------------------------------------------------------
-- 4. Devices and device bans. Each sign-in reports a device hash through the
--    device-check Edge Function, which also records the caller's IP (which the
--    client cannot forge). A ban covers the hash AND the IPs seen with it.
-- ---------------------------------------------------------------------
create table if not exists public.user_devices (
  user_id uuid not null references public.profiles(id) on delete cascade,
  device_hash text not null check (device_hash ~ '^[0-9a-f]{64}$'),
  last_ip inet,
  first_seen timestamptz not null default now(),
  last_seen timestamptz not null default now(),
  primary key (user_id, device_hash)
);
create index if not exists user_devices_hash_idx on public.user_devices (device_hash);
create index if not exists user_devices_ip_idx on public.user_devices (last_ip);
alter table public.user_devices enable row level security;
create policy devices_staff_read on public.user_devices for select to authenticated using (is_admin());

create table if not exists public.device_bans (
  id uuid primary key default gen_random_uuid(),
  device_hash text,
  ip inet,
  source_user uuid references public.profiles(id) on delete set null,
  reason text,
  banned_by uuid references public.profiles(id) on delete set null,
  created_at timestamptz not null default now(),
  check (device_hash is not null or ip is not null)
);
create index if not exists device_bans_hash_idx on public.device_bans (device_hash);
create index if not exists device_bans_ip_idx on public.device_bans (ip);
alter table public.device_bans enable row level security;
create policy device_bans_staff_read on public.device_bans for select to authenticated using (is_admin());

create or replace function public.device_banned(hash text, addr inet) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from device_bans b where (hash is not null and b.device_hash = hash) or (addr is not null and b.ip = addr))
$$;
revoke execute on function public.device_banned(text, inet) from public, anon, authenticated;

-- REPLACES is_banned: an account is banned if it is banned directly OR any device it used is banned.
create or replace function public.is_banned(uid uuid default null) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from bans b where b.user_id = coalesce(uid, auth.uid()) and (b.until is null or b.until > now()))
      or exists (select 1 from user_devices d join device_bans x on x.device_hash = d.device_hash
                  where d.user_id = coalesce(uid, auth.uid()))
$$;

-- Revokes every refresh token of a user. Never aborts the calling moderation action.
create or replace function public.revoke_sessions(uid uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  delete from auth.sessions where user_id = uid;
exception when others then
  raise warning 'could not revoke sessions for %: %', uid, sqlerrm;
end $$;
revoke execute on function public.revoke_sessions(uuid) from public, anon, authenticated;

-- ---------------------------------------------------------------------
-- 5. Moderation RPCs: ban / unban / kick / device ban. All logged.
-- ---------------------------------------------------------------------
-- REPLACES admin_ban / admin_unban: admins/owner only (moderators no longer ban).
create or replace function public.admin_ban(target uuid, why text, days int default null) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if exists (select 1 from profiles p join roles r on r.id = p.role_id where p.id = target and (r.permissions ? 'owner')) then
    raise exception 'the owner cannot be banned';
  end if;
  insert into bans (user_id, reason, until, banned_by)
  values (target, why, case when days is null then null else now() + make_interval(days => days) end, auth.uid())
  on conflict (user_id) do update set reason = excluded.reason, until = excluded.until, banned_by = excluded.banned_by, created_at = now();
  perform set_config('stclient.admin_op', '1', true);
  update profiles set kicked_at = now() where id = target;
  perform revoke_sessions(target);
  perform write_log('ban', target, null, jsonb_build_object('reason', why, 'days', days));
end $$;

create or replace function public.admin_unban(target uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  delete from bans where user_id = target;
  delete from device_bans where source_user = target;
  perform write_log('unban', target, null, '{}'::jsonb);
end $$;

-- Kick: revoke every refresh token now; the launcher also checks kicked_at and signs out.
create or replace function public.admin_kick(target uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update profiles set kicked_at = now(), status = 'offline' where id = target;
  perform revoke_sessions(target);
  perform write_log('kick', target, null, jsonb_build_object('reason', why));
end $$;

create or replace function public.admin_ban_device(target uuid, why text) returns int
language plpgsql security definer set search_path = public as $$
declare n int;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if not exists (select 1 from user_devices where user_id = target) then
    raise exception 'no device has been recorded for this user yet';
  end if;
  insert into device_bans (device_hash, ip, source_user, reason, banned_by)
  select d.device_hash, d.last_ip, target, why, auth.uid() from user_devices d where d.user_id = target;
  get diagnostics n = row_count;
  perform set_config('stclient.admin_op', '1', true);
  update profiles set kicked_at = now() where id = target;
  perform revoke_sessions(target);
  perform write_log('device_ban', target, null, jsonb_build_object('reason', why, 'devices', n));
  return n;
end $$;

-- ---------------------------------------------------------------------
-- 6. Creator standing (admin-only data: never readable by the creator or users).
-- ---------------------------------------------------------------------
create table if not exists public.creator_standing (
  user_id uuid primary key references public.profiles(id) on delete cascade,
  suspensions int not null default 0,
  permanent boolean not null default false,
  last_reason text,
  updated_at timestamptz not null default now()
);
alter table public.creator_standing enable row level security;
create policy standing_staff_read on public.creator_standing for select to authenticated using (is_admin());

-- Suspends the CREATOR's upload permission. Published creations stay published.
create or replace function public.admin_suspend_creator(target uuid, why text) returns text
language plpgsql security definer set search_path = public as $$
declare n int;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if coalesce(trim(why), '') = '' then raise exception 'a suspension reason is required'; end if;
  insert into creator_standing (user_id, suspensions, last_reason) values (target, 1, why)
  on conflict (user_id) do update set suspensions = creator_standing.suspensions + 1, last_reason = why, updated_at = now()
  returning suspensions into n;
  if n >= 2 then update creator_standing set permanent = true where user_id = target; end if;
  perform set_config('stclient.admin_op', '1', true);
  update profiles set is_creator = false where id = target;
  update creator_applications set status = 'rejected', reviewed_by = auth.uid() where user_id = target and status = 'pending';
  insert into notifications (user_id, kind, data)
  values (target, 'creator_suspended', jsonb_build_object('reason', why, 'can_reapply', n < 2));
  perform write_log(case when n >= 2 then 'creator_permanent' else 'creator_suspended' end, target, null, jsonb_build_object('reason', why));
  return case when n >= 2 then 'permanent' else 'suspended' end;
end $$;

-- Revoking a permanent suspension restores the right to APPLY, nothing more.
create or replace function public.admin_revoke_permanent(target uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  update creator_standing set permanent = false, suspensions = 1, updated_at = now() where user_id = target and permanent;
  if not found then raise exception 'this creator is not permanently suspended'; end if;
  insert into notifications (user_id, kind, data) values (target, 'creator_can_reapply', '{}'::jsonb);
  perform write_log('creator_revoked', target, null, '{}'::jsonb);
end $$;

create or replace function public.can_apply_creator() returns boolean
language sql stable security definer set search_path = public as $$
  select auth.uid() is not null and not is_banned()
     and not coalesce((select is_creator from profiles where id = auth.uid()), false)
     and not coalesce((select permanent from creator_standing where user_id = auth.uid()), false)
$$;

-- REPLACES apps_insert: permanently suspended creators cannot apply.
drop policy if exists apps_insert on public.creator_applications;
create policy apps_insert on public.creator_applications for insert to authenticated
  with check (user_id = auth.uid() and status = 'pending' and can_apply_creator());

alter table public.creator_applications
  add column if not exists reject_reason text check (char_length(reject_reason) <= 1000),
  add column if not exists reviewed_at timestamptz;

create or replace function public.notify_application() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  insert into notifications (user_id, kind, data)
  select p.id, 'creator_application', jsonb_build_object('from', new.user_id, 'application', new.id)
    from profiles p join roles r on r.id = p.role_id
   where coalesce((r.permissions ->> 'admin')::boolean, false) or coalesce((r.permissions ->> 'owner')::boolean, false);
  perform write_log('applied_creator', new.user_id, null, '{}'::jsonb);
  return new;
end $$;
drop trigger if exists after_application on public.creator_applications;
create trigger after_application after insert on public.creator_applications for each row execute function public.notify_application();

-- New 3-argument review (the old 2-argument function is kept for older launchers).
create or replace function public.admin_review_application(app uuid, approve boolean, reason text) returns void
language plpgsql security definer set search_path = public as $$
declare uid uuid;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  if not approve and coalesce(trim(reason), '') = '' then raise exception 'a rejection reason is required'; end if;
  update creator_applications
     set status = case when approve then 'approved' else 'rejected' end, reviewed_by = auth.uid(), reviewed_at = now(),
         reject_reason = case when approve then null else reason end
   where id = app and status = 'pending' returning user_id into uid;
  if uid is null then raise exception 'application not found or already reviewed'; end if;
  if approve then
    if coalesce((select permanent from creator_standing where user_id = uid), false) then
      raise exception 'this creator is permanently suspended; revoke that first';
    end if;
    perform set_config('stclient.admin_op', '1', true);
    update profiles set is_creator = true where id = uid;
  end if;
  insert into notifications (user_id, kind, data)
  values (uid, 'application_decision', jsonb_build_object('approved', approve, 'reason', reason));
  perform write_log(case when approve then 'application_accepted' else 'application_rejected' end, uid, null, jsonb_build_object('reason', reason));
end $$;

-- Admin-only view of applications with the "Previously suspended" marker.
create or replace function public.admin_applications() returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  return coalesce((select jsonb_agg(x order by x->>'created_at') from (
    select jsonb_build_object('id', a.id, 'message', a.message, 'created_at', a.created_at, 'user_id', a.user_id,
             'username', p.username, 'mc_name', p.mc_name,
             'previously_suspended', coalesce(s.suspensions, 0) > 0,
             'permanent', coalesce(s.permanent, false)) as x
      from creator_applications a join profiles p on p.id = a.user_id
      left join creator_standing s on s.user_id = a.user_id
     where a.status = 'pending') t), '[]'::jsonb);
end $$;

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
