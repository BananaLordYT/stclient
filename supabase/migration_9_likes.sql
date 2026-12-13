-- =====================================================================
-- STClient migration 9: likes for Library instances (Community only) and community content.
--  * library_likes table; library_view gains `likes` (appended at the end).
--  * Nobody can like their own instance/upload, and Default Library instances cannot be liked.
--  * like_toggle(target_type, target_id) -> {liked, likes}; my_likes(target_type) lists what I liked.
--  * Library instance updates: a creator publishes a new version that replaces an old entry
--    (library_replace); launchers that installed the old one get offered the update (library_latest).
--  * Chat attachments: images and files up to 50 MB (stored on B2), one per message.
--  * Friend cards: the server a friend plays on (friends only, can be turned off) for "Join".
--  * public_stats(): players online now / playing now / accounts, for the website counters.
-- Run once in the Supabase SQL editor after migration 8.
-- =====================================================================
begin;

create table if not exists public.library_likes (
  library_id uuid not null references public.library_instances(id) on delete cascade,
  user_id uuid not null references public.profiles(id) on delete cascade,
  created_at timestamptz not null default now(),
  primary key (library_id, user_id)
);
alter table public.library_likes enable row level security;
drop policy if exists library_likes_read on public.library_likes;
create policy library_likes_read on public.library_likes for select to anon, authenticated using (true);
-- Writes go through like_toggle only.

-- Uploads: block liking your own (direct inserts too).
drop policy if exists likes_insert on public.upload_likes;
create policy likes_insert on public.upload_likes for insert to authenticated
  with check (user_id = auth.uid() and not is_banned()
              and not exists (select 1 from uploads u where u.id = upload_id and u.creator_id = auth.uid()));

create or replace function public.like_toggle(target_type text, target_id uuid)
returns jsonb language plpgsql security definer set search_path = public as $$
#variable_conflict use_variable
declare
  me uuid := auth.uid();
  owner uuid;
  is_def boolean;
  now_liked boolean;
  total bigint;
begin
  if me is null then raise exception 'sign in to STClient to like things'; end if;
  if is_banned() then raise exception 'your account is banned'; end if;
  if target_type = 'library' then
    select l.creator_id, coalesce(l.is_default, false) into owner, is_def
      from library_instances l where l.id = target_id and l.status = 'published';
    if not found then raise exception 'instance not found'; end if;
    if is_def then raise exception 'Default instances cannot be liked'; end if;
    if owner = me then raise exception 'you cannot like your own instance'; end if;
    if exists (select 1 from library_likes x where x.library_id = target_id and x.user_id = me) then
      delete from library_likes x where x.library_id = target_id and x.user_id = me; now_liked := false;
    else
      insert into library_likes(library_id, user_id) values (target_id, me); now_liked := true;
    end if;
    select count(*) into total from library_likes x where x.library_id = target_id;
  elsif target_type = 'upload' then
    select u.creator_id into owner from uploads u where u.id = target_id;
    if not found then raise exception 'content not found'; end if;
    if owner = me then raise exception 'you cannot like your own content'; end if;
    if exists (select 1 from upload_likes x where x.upload_id = target_id and x.user_id = me) then
      delete from upload_likes x where x.upload_id = target_id and x.user_id = me; now_liked := false;
    else
      insert into upload_likes(upload_id, user_id) values (target_id, me); now_liked := true;
    end if;
    select count(*) into total from upload_likes x where x.upload_id = target_id;
  else
    raise exception 'unknown like target %', target_type;
  end if;
  return jsonb_build_object('liked', now_liked, 'likes', total);
end $$;
revoke all on function public.like_toggle(text, uuid) from public, anon;
grant execute on function public.like_toggle(text, uuid) to authenticated;

create or replace function public.my_likes(target_type text)
returns setof uuid language sql stable security definer set search_path = public as $$
  select library_id from library_likes where target_type = 'library' and user_id = auth.uid()
  union all
  select upload_id from upload_likes where target_type = 'upload' and user_id = auth.uid()
$$;
grant execute on function public.my_likes(text) to authenticated;

-- REPLACES library_view: likes appended at the end.
create or replace view public.library_view with (security_invoker = true) as
select l.id, l.name, l.description, l.mc_version, l.loader, l.loader_version, l.mods, l.downloads, l.created_at,
       l.creator_id, p.username as creator_name, r.name as role_name, r.color as role_color, (r.id is not null) as official,
       l.file_id, l.thumbnail_id,
       l.banner_id, l.banner_color, coalesce(array_length(l.part_ids, 1), 0) as part_count, l.total_size,
       l.is_default,
       (select count(*) from library_likes x where x.library_id = l.id) as likes
from library_instances l
join profiles p on p.id = l.creator_id
left join roles r on r.id = p.role_id
where l.status = 'published';

-- ---------------------------------------------------------------------
-- Library instance updates
-- ---------------------------------------------------------------------
alter table public.library_instances add column if not exists replaced_by uuid references public.library_instances(id) on delete set null;

-- The new entry takes over the old one: downloads, likes and the Default flag move over,
-- the old entry is hidden and points at the new one.
create or replace function public.library_replace(old_id uuid, new_id uuid) returns void
language plpgsql security definer set search_path = public as $$
#variable_conflict use_variable
declare o library_instances; n library_instances;
begin
  select * into o from library_instances where id = old_id;
  select * into n from library_instances where id = new_id;
  if o.id is null or n.id is null then raise exception 'library entry not found'; end if;
  if old_id = new_id then raise exception 'pick a different entry'; end if;
  if not (is_admin() or (o.creator_id = auth.uid() and n.creator_id = auth.uid())) then raise exception 'you can only update your own instances'; end if;
  if o.status <> 'published' then raise exception 'that entry was already replaced or removed'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update library_instances set downloads = downloads + o.downloads, is_default = o.is_default or n.is_default where id = new_id;
  insert into library_likes(library_id, user_id) select new_id, x.user_id from library_likes x where x.library_id = old_id on conflict do nothing;
  update library_instances set status = 'removed', replaced_by = new_id where id = old_id;
  perform write_log('library_updated', o.creator_id, n.name, jsonb_build_object('old', old_id, 'new', new_id));
end $$;
revoke all on function public.library_replace(uuid, uuid) from public, anon;
grant execute on function public.library_replace(uuid, uuid) to authenticated;

-- Newest version of an installed entry (follows replaced_by), or null when it is still the newest.
create or replace function public.library_latest(lib uuid) returns jsonb
language plpgsql stable security definer set search_path = public as $$
#variable_conflict use_variable
declare cur uuid := lib; nxt uuid; hops int := 0; r library_instances;
begin
  loop
    select replaced_by into nxt from library_instances where id = cur;
    exit when nxt is null or hops > 20;
    cur := nxt; hops := hops + 1;
  end loop;
  if cur = lib then return null; end if;
  select * into r from library_instances where id = cur and status = 'published';
  if r.id is null then return null; end if;
  return jsonb_build_object('id', r.id, 'name', r.name, 'mc_version', r.mc_version, 'loader', r.loader, 'created_at', r.created_at);
end $$;
grant execute on function public.library_latest(uuid) to anon, authenticated;

-- ---------------------------------------------------------------------
-- Chat attachments
-- ---------------------------------------------------------------------
alter table public.file_objects drop constraint if exists file_objects_purpose_check;
alter table public.file_objects add constraint file_objects_purpose_check
  check (purpose in ('mod','modpack','resourcepack','shader','library','thumbnail','screenshot','instance','banner','avatar','chat_image','chat_file'));

alter table public.messages add column if not exists file_id uuid references public.file_objects(id) on delete set null;
alter table public.messages add column if not exists file_name text;
alter table public.messages add column if not exists file_size bigint;
alter table public.messages add column if not exists file_kind text check (file_kind in ('image','file'));
-- a message with an attachment may have no text
alter table public.messages drop constraint if exists messages_body_check;
alter table public.messages add constraint messages_body_check
  check (char_length(body) <= 2000 and (char_length(body) >= 1 or file_id is not null));

-- The attachment must be a finished chat upload of the sender.
create or replace function public.check_message_file() returns trigger
language plpgsql security definer set search_path = public as $$
declare f file_objects;
begin
  if new.file_id is null then return new; end if;
  if tg_op = 'UPDATE' and new.file_id is not distinct from old.file_id then return new; end if;
  select * into f from file_objects where id = new.file_id;
  if f.id is null or f.status <> 'ready' or f.owner_id is distinct from new.sender_id or f.purpose not in ('chat_image','chat_file') then
    raise exception 'attachment is not a finished upload of yours';
  end if;
  new.file_name := f.filename;
  new.file_size := f.size;
  new.file_kind := case when f.purpose = 'chat_image' then 'image' else 'file' end;
  return new;
end $$;
drop trigger if exists check_message_file on public.messages;
create trigger check_message_file before insert or update on public.messages for each row execute function public.check_message_file();

-- ---------------------------------------------------------------------
-- Game presence for friends (server + version), readable by friends only
-- ---------------------------------------------------------------------
create table if not exists public.game_presence (
  user_id uuid primary key references public.profiles(id) on delete cascade,
  server text check (char_length(server) <= 120),
  game text check (char_length(game) <= 60),
  updated_at timestamptz not null default now()
);
alter table public.game_presence enable row level security;
drop policy if exists game_presence_read on public.game_presence;
create policy game_presence_read on public.game_presence for select to authenticated
  using (user_id = auth.uid() or are_friends(user_id, auth.uid()));
-- writes only through set_game_presence

alter table public.profiles add column if not exists share_server boolean not null default true;

create or replace function public.set_game_presence(server text, game text) returns void
language plpgsql security definer set search_path = public as $$
#variable_conflict use_variable
declare me uuid := auth.uid(); share boolean;
begin
  if me is null then return; end if;
  select p.share_server into share from profiles p where p.id = me;
  if server is not null and server !~ '^[A-Za-z0-9.\-]{1,100}(:[0-9]{1,5})?$' then server := null; end if;
  insert into game_presence(user_id, server, game, updated_at)
  values (me, case when share then server end, left(game, 60), now())
  on conflict (user_id) do update set server = excluded.server, game = excluded.game, updated_at = now();
end $$;
grant execute on function public.set_game_presence(text, text) to authenticated;

do $$ begin
  alter publication supabase_realtime add table public.game_presence;
exception when duplicate_object then null; end $$;
do $$ begin
  alter publication supabase_realtime add table public.conversation_members;
exception when duplicate_object then null; end $$;

-- ---------------------------------------------------------------------
-- Website counters (numbers only, no personal data)
-- ---------------------------------------------------------------------
create or replace function public.public_stats() returns jsonb
language sql stable security definer set search_path = public as $$
  select jsonb_build_object(
    'online', (select count(*) from profiles where status <> 'offline' and last_seen > now() - interval '6 minutes'),
    'playing', (select count(*) from profiles where status = 'playing' and last_seen > now() - interval '6 minutes'),
    'accounts', (select count(*) from profiles),
    'library', (select count(*) from library_instances where status = 'published')
  )
$$;
grant execute on function public.public_stats() to anon, authenticated;

commit;
