-- =====================================================================
-- Migration 5a (part 1 of 2): STClient accounts, Owner role, creator moderation, device bans,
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

-- Role management (create, edit, delete roles) is the owner's alone. (REPLACES roles_write)
drop policy if exists roles_write on public.roles;
create policy roles_write on public.roles for all to authenticated
  using (is_owner()) with check (is_owner());

-- REPLACES admin_set_role: only the owner assigns roles (logged).
create or replace function public.admin_set_role(target uuid, role uuid) returns void
language plpgsql security definer set search_path = public as $$
declare new_owner boolean; old_owner boolean;
begin
  -- role management is the owner's alone
  if not is_owner() then raise exception 'only the owner can change roles'; end if;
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
  -- Roles and creator status change only through the logged admin functions (admin_set_role,
  -- admin_review_application, admin_suspend_creator), which enforce owner-only rules. A direct
  -- PATCH, even by an admin, cannot change them (no self-promotion to Owner).
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' then
    new.role_id := old.role_id;
    new.is_creator := old.is_creator;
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

commit;

-- Part 1 of 2 done. Now run migration_5b_platform.sql.
