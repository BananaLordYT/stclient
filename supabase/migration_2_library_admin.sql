-- =====================================================================
-- Migration 2: Library, verified Minecraft login, admin tools.
-- Run AFTER schema.sql, in Supabase -> SQL Editor.
-- =====================================================================

-- Whoever signs in with one of these Minecraft names (verified through Microsoft)
-- becomes Admin. Keep names lowercase.
create table public.bootstrap_admins (mc_name text primary key);
alter table public.bootstrap_admins enable row level security;  -- no policies: only the edge function can read it
insert into public.bootstrap_admins values ('bananalordcool') on conflict do nothing;

create unique index profiles_mc_uuid on public.profiles (mc_uuid) where mc_uuid is not null;

alter table public.reports drop constraint reports_target_type_check;
alter table public.reports add constraint reports_target_type_check check (target_type in ('upload','user','comment','library'));

-- ---------- Library: shareable instance definitions ----------
create table public.library_instances (
  id uuid primary key default gen_random_uuid(),
  creator_id uuid not null references public.profiles(id) on delete cascade,
  name text not null check (char_length(name) between 3 and 60),
  description text not null default '' check (char_length(description) <= 3000),
  mc_version text not null,
  loader text check (loader in ('fabric','quilt','forge','neoforge')),
  loader_version text,
  mods jsonb not null default '[]' check (jsonb_typeof(mods) = 'array' and jsonb_array_length(mods) <= 300),
  downloads integer not null default 0,
  status text not null default 'published' check (status in ('published','removed')),
  created_at timestamptz not null default now()
);
create index library_idx on public.library_instances (created_at desc);
alter table public.library_instances enable row level security;

create or replace function public.protect_library() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_uploads') then
    new.creator_id := old.creator_id;
    new.status := old.status;
    new.downloads := old.downloads;
  end if;
  return new;
end $$;
create trigger protect_library_cols before update on public.library_instances for each row execute function public.protect_library();

create policy lib_read on public.library_instances for select to anon, authenticated
  using (status = 'published' or creator_id = auth.uid() or has_perm('manage_uploads'));
create policy lib_insert on public.library_instances for insert to authenticated
  with check (creator_id = auth.uid() and (is_creator() or has_perm('manage_uploads')) and not is_banned());
create policy lib_update on public.library_instances for update to authenticated
  using (creator_id = auth.uid() or has_perm('manage_uploads')) with check (creator_id = auth.uid() or has_perm('manage_uploads'));
create policy lib_delete on public.library_instances for delete to authenticated
  using (creator_id = auth.uid() or has_perm('manage_uploads'));

-- "official" = published by someone who holds a staff role
create view public.library_view with (security_invoker = true) as
select l.id, l.name, l.description, l.mc_version, l.loader, l.loader_version, l.mods, l.downloads, l.created_at,
       l.creator_id, p.username as creator_name, r.name as role_name, r.color as role_color, (r.id is not null) as official
from library_instances l
join profiles p on p.id = l.creator_id
left join roles r on r.id = p.role_id
where l.status = 'published';
grant select on public.library_view to anon, authenticated;

create or replace function public.increment_library_download(lib uuid) returns void
language sql security definer set search_path = public as $$
  update library_instances set downloads = downloads + 1 where id = lib and status = 'published'
$$;

create or replace function public.admin_remove_library(lib uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_uploads') then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances set status = 'removed' where id = lib;
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'remove_library', lib::text, jsonb_build_object('reason', why));
end $$;

-- ---------- Admin tab: look at a member's account ----------
create or replace function public.admin_member_detail(target uuid) returns jsonb
language plpgsql stable security definer set search_path = public as $$
begin
  if not (has_perm('manage_users') or has_perm('manage_reports') or has_perm('ban')) then raise exception 'forbidden'; end if;
  return jsonb_build_object(
    'profile', (select to_jsonb(p) - 'friends_only_messages' from profiles p where p.id = target),
    'role', (select to_jsonb(r) from profiles p join roles r on r.id = p.role_id where p.id = target),
    'ban', (select to_jsonb(b) from bans b where b.user_id = target),
    'uploads', (select count(*) from uploads where creator_id = target),
    'library', (select count(*) from library_instances where creator_id = target),
    'reports_against', (select count(*) from reports where target_type = 'user' and target_id = target::text),
    'recent_uploads', coalesce((select jsonb_agg(jsonb_build_object('id', id, 'title', title, 'kind', kind, 'status', status))
                                from (select * from uploads where creator_id = target order by created_at desc limit 10) u), '[]'::jsonb)
  );
end $$;
