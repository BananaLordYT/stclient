-- =====================================================================
-- Migration 7: the Owner is BananaLordCool only, and Default Library entries.
--
-- REVIEW BEFORE RUNNING. Run AFTER migration 6. Runs as one transaction: if anything fails,
-- nothing changes.
--
-- 1. Owner lock. The "owner" permission only counts for the STClient account named
--    BananaLordCool (case-insensitive). No other account can be given a role with the owner
--    permission, and no role can gain the owner permission while someone else holds it.
--    Accounts other than BananaLordCool that hold an owner role now are moved to Admin.
--    The account BananaLordCool gets the Owner role (if the account exists already; if it
--    does not, register it and run the UPDATE at the end of section 1 again).
--    Usernames cannot be changed by clients (protect_profile), so the name cannot be taken over.
--
-- 2. Default Library entries. library_instances.is_default (false by default). Only admins
--    (and the owner) can publish an entry as Default or move an entry in or out of Default
--    (admin_set_library_default, logged). library_view gains the is_default column (appended).
-- =====================================================================
begin;

-- ---------------------------------------------------------------------
-- 1. Owner lock
-- ---------------------------------------------------------------------
create or replace function public.owner_username() returns text
language sql immutable as $$ select 'bananalordcool'::text $$;

-- REPLACES has_perm: "owner" (and therefore every permission it implies) only counts for the
-- owner account. "admin" still implies every permission except owner-only ones.
create or replace function public.has_perm(p text) returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((
    select coalesce((r.permissions ->> p)::boolean, false) and (p <> 'owner' or lower(pr.username) = owner_username())
        or (p <> 'owner' and coalesce((r.permissions ->> 'admin')::boolean, false))
        or (coalesce((r.permissions ->> 'owner')::boolean, false) and lower(pr.username) = owner_username())
    from profiles pr join roles r on r.id = pr.role_id where pr.id = auth.uid()
  ), false)
$$;

-- Accounts other than the owner that hold an owner role move to Admin.
update public.profiles p
   set role_id = (select id from public.roles where name = 'Admin')
  from public.roles r
 where r.id = p.role_id
   and coalesce((r.permissions ->> 'owner')::boolean, false)
   and lower(p.username) <> public.owner_username();

-- No other account can be given a role with the owner permission (any path, admin functions included).
create or replace function public.guard_owner_role() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if new.role_id is not null
     and lower(new.username) <> owner_username()
     and exists (select 1 from roles where id = new.role_id and coalesce((permissions ->> 'owner')::boolean, false)) then
    raise exception 'only BananaLordCool can hold the Owner role';
  end if;
  return new;
end $$;
drop trigger if exists guard_owner_role on public.profiles;
create trigger guard_owner_role before insert or update of role_id, username on public.profiles
  for each row execute function public.guard_owner_role();

-- A role cannot gain the owner permission while another account holds it.
create or replace function public.guard_owner_perm() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if coalesce((new.permissions ->> 'owner')::boolean, false)
     and exists (select 1 from profiles where role_id = new.id and lower(username) <> owner_username()) then
    raise exception 'only BananaLordCool can hold the Owner role';
  end if;
  return new;
end $$;
drop trigger if exists guard_owner_perm on public.roles;
create trigger guard_owner_perm before insert or update of permissions on public.roles
  for each row execute function public.guard_owner_perm();

-- Give the owner account the Owner role.
update public.profiles
   set role_id = (select id from public.roles where name = 'Owner')
 where lower(username) = public.owner_username();

-- ---------------------------------------------------------------------
-- 2. Default Library entries
-- ---------------------------------------------------------------------
alter table public.library_instances add column if not exists is_default boolean not null default false;

-- REPLACES lib_insert: only admins publish straight into Default.
drop policy if exists lib_insert on public.library_instances;
create policy lib_insert on public.library_instances for insert to authenticated
  with check (creator_id = auth.uid() and (is_creator() or has_perm('manage_uploads')) and not is_banned()
              and (not is_default or is_admin()));

-- REPLACES protect_library: is_default changes only through admin_set_library_default.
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
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' then
    new.is_default := old.is_default;
  end if;
  return new;
end $$;

create or replace function public.admin_set_library_default(lib uuid, val boolean) returns void
language plpgsql security definer set search_path = public as $$
declare owner uuid; t text;
begin
  if not is_admin() then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances set is_default = val where id = lib returning creator_id, name into owner, t;
  if owner is null then raise exception 'library entry not found'; end if;
  perform write_log(case when val then 'library_default_added' else 'library_default_removed' end, owner, t, jsonb_build_object('id', lib));
end $$;
revoke execute on function public.admin_set_library_default(uuid, boolean) from public, anon;
grant execute on function public.admin_set_library_default(uuid, boolean) to authenticated;

-- REPLACES library_view: is_default appended at the end.
create or replace view public.library_view with (security_invoker = true) as
select l.id, l.name, l.description, l.mc_version, l.loader, l.loader_version, l.mods, l.downloads, l.created_at,
       l.creator_id, p.username as creator_name, r.name as role_name, r.color as role_color, (r.id is not null) as official,
       l.file_id, l.thumbnail_id,
       l.banner_id, l.banner_color, coalesce(array_length(l.part_ids, 1), 0) as part_count, l.total_size,
       l.is_default
from library_instances l
join profiles p on p.id = l.creator_id
left join roles r on r.id = p.role_id
where l.status = 'published';

commit;
