-- =====================================================================
-- STClient community backend. Run once in Supabase -> SQL Editor.
-- Every table has Row Level Security ON; the launcher only ever uses the
-- publishable key, so these policies ARE the security model.
-- NEVER put your secret / service_role key in the launcher.
-- =====================================================================
create extension if not exists pgcrypto;

-- ---------- tables ----------
create table public.roles (
  id uuid primary key default gen_random_uuid(),
  name text unique not null,
  color text not null default '#ffffff',
  permissions jsonb not null default '{}'
);
insert into public.roles (name, color, permissions) values
  ('Admin', '#ff5555', '{"admin":true}'),
  ('Moderator', '#55aaff', '{"manage_reports":true,"manage_uploads":true,"ban":true}')
on conflict (name) do nothing;

create table public.profiles (
  id uuid primary key references auth.users(id) on delete cascade,
  username text not null check (username ~ '^[A-Za-z0-9_]{3,32}$'),
  display_name text,
  avatar_url text,
  mc_uuid text,
  mc_name text,
  role_id uuid references public.roles(id) on delete set null,
  is_creator boolean not null default false,
  status text not null default 'offline' check (status in ('online','offline','away','playing')),
  activity text,
  last_seen timestamptz default now(),
  friends_only_messages boolean not null default false,
  created_at timestamptz not null default now()
);
create unique index profiles_username_ci on public.profiles (lower(username));

create table public.bans (
  user_id uuid primary key references public.profiles(id) on delete cascade,
  reason text,
  until timestamptz,
  banned_by uuid references public.profiles(id) on delete set null,
  created_at timestamptz default now()
);

create table public.friendships (
  requester uuid not null references public.profiles(id) on delete cascade,
  addressee uuid not null references public.profiles(id) on delete cascade,
  status text not null default 'pending' check (status in ('pending','accepted')),
  created_at timestamptz default now(),
  primary key (requester, addressee),
  check (requester <> addressee)
);
create unique index friendships_pair on public.friendships (least(requester, addressee), greatest(requester, addressee));

create table public.blocks (
  blocker uuid not null references public.profiles(id) on delete cascade,
  blocked uuid not null references public.profiles(id) on delete cascade,
  primary key (blocker, blocked),
  check (blocker <> blocked)
);

create table public.uploads (
  id uuid primary key default gen_random_uuid(),
  creator_id uuid not null references public.profiles(id) on delete cascade,
  kind text not null check (kind in ('mod','modpack','resourcepack','shader')),
  title text not null check (char_length(title) between 3 and 80),
  description text not null default '' check (char_length(description) <= 5000),
  version text not null default '1.0.0',
  mc_versions text[] not null default '{}',
  loaders text[] not null default '{}',
  file_path text not null,
  file_size bigint,
  sha256 text,
  downloads integer not null default 0,
  status text not null default 'published' check (status in ('published','removed')),
  created_at timestamptz not null default now()
);
create index uploads_kind_idx on public.uploads (kind, created_at desc);

create table public.upload_likes (
  upload_id uuid not null references public.uploads(id) on delete cascade,
  user_id uuid not null references public.profiles(id) on delete cascade,
  primary key (upload_id, user_id)
);
create table public.upload_ratings (
  upload_id uuid not null references public.uploads(id) on delete cascade,
  user_id uuid not null references public.profiles(id) on delete cascade,
  stars int not null check (stars between 1 and 5),
  primary key (upload_id, user_id)
);
create table public.upload_comments (
  id uuid primary key default gen_random_uuid(),
  upload_id uuid not null references public.uploads(id) on delete cascade,
  user_id uuid not null references public.profiles(id) on delete cascade,
  body text not null check (char_length(body) between 1 and 1000),
  created_at timestamptz not null default now()
);

create table public.reports (
  id uuid primary key default gen_random_uuid(),
  reporter_id uuid not null references public.profiles(id) on delete cascade,
  target_type text not null check (target_type in ('upload','user','comment')),
  target_id text not null,
  reason text not null check (char_length(reason) between 3 and 1000),
  status text not null default 'open' check (status in ('open','resolved','dismissed')),
  handled_by uuid references public.profiles(id) on delete set null,
  created_at timestamptz not null default now()
);

create table public.creator_applications (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null references public.profiles(id) on delete cascade,
  message text not null default '',
  status text not null default 'pending' check (status in ('pending','approved','rejected')),
  reviewed_by uuid references public.profiles(id) on delete set null,
  created_at timestamptz not null default now()
);
create unique index one_pending_application on public.creator_applications (user_id) where status = 'pending';

create table public.conversations (
  id uuid primary key default gen_random_uuid(),
  is_group boolean not null default false,
  name text,
  created_by uuid references public.profiles(id) on delete set null,
  created_at timestamptz not null default now()
);
create table public.conversation_members (
  conversation_id uuid not null references public.conversations(id) on delete cascade,
  user_id uuid not null references public.profiles(id) on delete cascade,
  primary key (conversation_id, user_id)
);
create table public.messages (
  id uuid primary key default gen_random_uuid(),
  conversation_id uuid not null references public.conversations(id) on delete cascade,
  sender_id uuid not null references public.profiles(id) on delete cascade,
  body text not null check (char_length(body) between 1 and 2000),
  created_at timestamptz not null default now()
);
create index messages_conv_idx on public.messages (conversation_id, created_at desc);

create table public.notifications (
  id uuid primary key default gen_random_uuid(),
  user_id uuid not null references public.profiles(id) on delete cascade,
  kind text not null,
  data jsonb not null default '{}',
  read boolean not null default false,
  created_at timestamptz not null default now()
);
create table public.moderation_logs (
  id uuid primary key default gen_random_uuid(),
  actor_id uuid references public.profiles(id) on delete set null,
  action text not null,
  target text,
  details jsonb not null default '{}',
  created_at timestamptz not null default now()
);
create table public.discussions (
  id uuid primary key default gen_random_uuid(),
  author_id uuid not null references public.profiles(id) on delete cascade,
  title text not null check (char_length(title) between 3 and 120),
  body text not null check (char_length(body) <= 5000),
  created_at timestamptz not null default now()
);
create table public.discussion_replies (
  id uuid primary key default gen_random_uuid(),
  discussion_id uuid not null references public.discussions(id) on delete cascade,
  author_id uuid not null references public.profiles(id) on delete cascade,
  body text not null check (char_length(body) between 1 and 2000),
  created_at timestamptz not null default now()
);

-- ---------- helper functions ----------
create or replace function public.has_perm(p text) returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((
    select coalesce((r.permissions ->> p)::boolean, false) or coalesce((r.permissions ->> 'admin')::boolean, false)
    from profiles pr join roles r on r.id = pr.role_id where pr.id = auth.uid()
  ), false)
$$;

create or replace function public.is_banned(uid uuid default null) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from bans b where b.user_id = coalesce(uid, auth.uid()) and (b.until is null or b.until > now()))
$$;

create or replace function public.is_creator() returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((select is_creator from profiles where id = auth.uid()), false)
$$;

create or replace function public.are_friends(a uuid, b uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from friendships f where f.status = 'accepted'
    and ((f.requester = a and f.addressee = b) or (f.requester = b and f.addressee = a)))
$$;

create or replace function public.blocked_between(a uuid, b uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from blocks k where (k.blocker = a and k.blocked = b) or (k.blocker = b and k.blocked = a))
$$;

create or replace function public.is_member(cid uuid) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from conversation_members m where m.conversation_id = cid and m.user_id = auth.uid())
$$;

-- may the caller post in this conversation right now?
create or replace function public.can_post(cid uuid) returns boolean
language plpgsql stable security definer set search_path = public as $$
declare me uuid := auth.uid(); other uuid; grp boolean;
begin
  if me is null or is_banned(me) or not is_member(cid) then return false; end if;
  select is_group into grp from conversations where id = cid;
  if grp then return true; end if;
  select user_id into other from conversation_members where conversation_id = cid and user_id <> me limit 1;
  if other is null then return false; end if;
  if blocked_between(me, other) then return false; end if;
  if (select friends_only_messages from profiles where id = other) and not are_friends(me, other) then return false; end if;
  return true;
end $$;

-- ---------- triggers ----------
create or replace function public.handle_new_user() returns trigger
language plpgsql security definer set search_path = public as $$
declare base text; uname text;
begin
  base := regexp_replace(coalesce(new.raw_user_meta_data ->> 'username', 'player'), '[^A-Za-z0-9_]', '', 'g');
  if length(base) < 3 then base := 'player'; end if;
  uname := left(base, 32);
  while exists (select 1 from profiles where lower(username) = lower(uname)) loop
    uname := left(base, 26) || '_' || substr(md5(random()::text), 1, 5);
  end loop;
  insert into profiles (id, username, display_name) values (new.id, uname, uname);
  return new;
end $$;
create trigger on_auth_user_created after insert on auth.users for each row execute function public.handle_new_user();

-- users cannot promote themselves; admin RPCs set stclient.admin_op to bypass
create or replace function public.protect_profile() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_users') then
    new.role_id := old.role_id;
    new.is_creator := old.is_creator;
    new.mc_uuid := old.mc_uuid;
    new.mc_name := old.mc_name;
  end if;
  return new;
end $$;
create trigger protect_profile_cols before update on public.profiles for each row execute function public.protect_profile();

create or replace function public.protect_upload() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and coalesce(current_setting('stclient.admin_op', true), '') <> '1' and not has_perm('manage_uploads') then
    new.creator_id := old.creator_id;
    new.status := old.status;
    new.downloads := old.downloads;
    new.file_path := old.file_path;
    new.file_size := old.file_size;
    new.sha256 := old.sha256;
  end if;
  return new;
end $$;
create trigger protect_upload_cols before update on public.uploads for each row execute function public.protect_upload();

create or replace function public.on_block() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  delete from friendships where (requester = new.blocker and addressee = new.blocked) or (requester = new.blocked and addressee = new.blocker);
  return new;
end $$;
create trigger after_block after insert on public.blocks for each row execute function public.on_block();

create or replace function public.notify_friend_request() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  insert into notifications (user_id, kind, data)
  values (new.addressee, 'friend_request', jsonb_build_object('from', new.requester));
  return new;
end $$;
create trigger after_friend_request after insert on public.friendships for each row execute function public.notify_friend_request();

create or replace function public.notify_comment() returns trigger
language plpgsql security definer set search_path = public as $$
declare owner uuid;
begin
  select creator_id into owner from uploads where id = new.upload_id;
  if owner is not null and owner <> new.user_id then
    insert into notifications (user_id, kind, data)
    values (owner, 'comment', jsonb_build_object('upload', new.upload_id, 'from', new.user_id));
  end if;
  return new;
end $$;
create trigger after_comment after insert on public.upload_comments for each row execute function public.notify_comment();

-- ---------- RPCs ----------
create or replace function public.increment_download(upload uuid) returns void
language sql security definer set search_path = public as $$
  update uploads set downloads = downloads + 1 where id = upload and status = 'published'
$$;

create or replace function public.start_dm(other uuid) returns uuid
language plpgsql security definer set search_path = public as $$
declare me uuid := auth.uid(); cid uuid;
begin
  if me is null then raise exception 'not signed in'; end if;
  if is_banned(me) then raise exception 'you are banned'; end if;
  if other = me then raise exception 'cannot message yourself'; end if;
  if blocked_between(me, other) then raise exception 'cannot message this user'; end if;
  if (select friends_only_messages from profiles where id = other) and not are_friends(me, other) then
    raise exception 'this user only accepts messages from friends';
  end if;
  select c.id into cid from conversations c
   where not c.is_group
     and exists (select 1 from conversation_members m where m.conversation_id = c.id and m.user_id = me)
     and exists (select 1 from conversation_members m where m.conversation_id = c.id and m.user_id = other)
   limit 1;
  if cid is null then
    insert into conversations (is_group, created_by) values (false, me) returning id into cid;
    insert into conversation_members (conversation_id, user_id) values (cid, me), (cid, other);
  end if;
  return cid;
end $$;

create or replace function public.create_group(group_name text, members uuid[]) returns uuid
language plpgsql security definer set search_path = public as $$
declare me uuid := auth.uid(); cid uuid; m uuid;
begin
  if me is null or is_banned(me) then raise exception 'not allowed'; end if;
  insert into conversations (is_group, name, created_by) values (true, left(group_name, 60), me) returning id into cid;
  insert into conversation_members values (cid, me);
  foreach m in array members loop
    if m <> me and are_friends(me, m) then insert into conversation_members values (cid, m) on conflict do nothing; end if;
  end loop;
  return cid;
end $$;

create or replace function public.admin_ban(target uuid, why text, days int default null) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('ban') then raise exception 'forbidden'; end if;
  insert into bans (user_id, reason, until, banned_by)
  values (target, why, case when days is null then null else now() + make_interval(days => days) end, auth.uid())
  on conflict (user_id) do update set reason = excluded.reason, until = excluded.until, banned_by = excluded.banned_by, created_at = now();
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'ban', target::text, jsonb_build_object('reason', why, 'days', days));
end $$;

create or replace function public.admin_unban(target uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('ban') then raise exception 'forbidden'; end if;
  delete from bans where user_id = target;
  insert into moderation_logs (actor_id, action, target) values (auth.uid(), 'unban', target::text);
end $$;

create or replace function public.admin_review_application(app uuid, approve boolean) returns void
language plpgsql security definer set search_path = public as $$
declare uid uuid;
begin
  if not has_perm('manage_creators') then raise exception 'forbidden'; end if;
  update creator_applications set status = case when approve then 'approved' else 'rejected' end, reviewed_by = auth.uid()
   where id = app and status = 'pending' returning user_id into uid;
  if uid is null then raise exception 'application not found or already reviewed'; end if;
  if approve then
    perform set_config('stclient.admin_op', '1', true);
    update profiles set is_creator = true where id = uid;
  end if;
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'review_application', uid::text, jsonb_build_object('approved', approve));
end $$;

create or replace function public.admin_remove_upload(upload uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_uploads') then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update uploads set status = 'removed' where id = upload;
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'remove_upload', upload::text, jsonb_build_object('reason', why));
end $$;

create or replace function public.admin_set_role(target uuid, role uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_roles') then raise exception 'forbidden'; end if;
  perform set_config('stclient.admin_op', '1', true);
  update profiles set role_id = role where id = target;
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'set_role', target::text, jsonb_build_object('role', role));
end $$;

create or replace function public.admin_resolve_report(report uuid, resolution text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not has_perm('manage_reports') then raise exception 'forbidden'; end if;
  if resolution not in ('resolved','dismissed') then raise exception 'bad resolution'; end if;
  update reports set status = resolution, handled_by = auth.uid() where id = report;
  insert into moderation_logs (actor_id, action, target, details)
  values (auth.uid(), 'resolve_report', report::text, jsonb_build_object('resolution', resolution));
end $$;

-- ---------- public view for browsing uploads ----------
create view public.uploads_view with (security_invoker = true) as
select u.id, u.kind, u.title, u.description, u.version, u.mc_versions, u.loaders, u.downloads,
       u.file_size, u.file_path, u.sha256, u.created_at, u.creator_id,
       p.username as creator_name,
       (select count(*) from upload_likes l where l.upload_id = u.id) as likes,
       (select round(avg(stars)::numeric, 2) from upload_ratings r where r.upload_id = u.id) as rating,
       (select count(*) from upload_comments c where c.upload_id = u.id) as comments
from uploads u join profiles p on p.id = u.creator_id
where u.status = 'published';
grant select on public.uploads_view to anon, authenticated;

-- ---------- Row Level Security ----------
alter table public.roles enable row level security;
alter table public.profiles enable row level security;
alter table public.bans enable row level security;
alter table public.friendships enable row level security;
alter table public.blocks enable row level security;
alter table public.uploads enable row level security;
alter table public.upload_likes enable row level security;
alter table public.upload_ratings enable row level security;
alter table public.upload_comments enable row level security;
alter table public.reports enable row level security;
alter table public.creator_applications enable row level security;
alter table public.conversations enable row level security;
alter table public.conversation_members enable row level security;
alter table public.messages enable row level security;
alter table public.notifications enable row level security;
alter table public.moderation_logs enable row level security;
alter table public.discussions enable row level security;
alter table public.discussion_replies enable row level security;

create policy roles_read on public.roles for select to anon, authenticated using (true);
create policy roles_write on public.roles for all to authenticated using (has_perm('manage_roles')) with check (has_perm('manage_roles'));

create policy profiles_read on public.profiles for select to anon, authenticated using (true);
create policy profiles_update_own on public.profiles for update to authenticated using (id = auth.uid()) with check (id = auth.uid());
create policy profiles_admin_update on public.profiles for update to authenticated using (has_perm('manage_users')) with check (has_perm('manage_users'));

create policy bans_read on public.bans for select to authenticated using (user_id = auth.uid() or has_perm('ban'));

create policy fr_read on public.friendships for select to authenticated using (requester = auth.uid() or addressee = auth.uid());
create policy fr_insert on public.friendships for insert to authenticated
  with check (requester = auth.uid() and status = 'pending' and not blocked_between(requester, addressee) and not is_banned());
create policy fr_accept on public.friendships for update to authenticated
  using (addressee = auth.uid()) with check (addressee = auth.uid() and status = 'accepted');
create policy fr_delete on public.friendships for delete to authenticated using (requester = auth.uid() or addressee = auth.uid());

create policy blocks_own on public.blocks for all to authenticated using (blocker = auth.uid()) with check (blocker = auth.uid());

create policy uploads_read on public.uploads for select to anon, authenticated
  using (status = 'published' or creator_id = auth.uid() or has_perm('manage_uploads'));
create policy uploads_insert on public.uploads for insert to authenticated
  with check (creator_id = auth.uid() and is_creator() and not is_banned());
create policy uploads_update on public.uploads for update to authenticated
  using (creator_id = auth.uid() or has_perm('manage_uploads')) with check (creator_id = auth.uid() or has_perm('manage_uploads'));
create policy uploads_delete on public.uploads for delete to authenticated
  using (creator_id = auth.uid() or has_perm('manage_uploads'));

create policy likes_read on public.upload_likes for select to anon, authenticated using (true);
create policy likes_insert on public.upload_likes for insert to authenticated with check (user_id = auth.uid() and not is_banned());
create policy likes_delete on public.upload_likes for delete to authenticated using (user_id = auth.uid());

create policy ratings_read on public.upload_ratings for select to anon, authenticated using (true);
create policy ratings_insert on public.upload_ratings for insert to authenticated with check (user_id = auth.uid() and not is_banned());
create policy ratings_update on public.upload_ratings for update to authenticated using (user_id = auth.uid()) with check (user_id = auth.uid());
create policy ratings_delete on public.upload_ratings for delete to authenticated using (user_id = auth.uid());

create policy comments_read on public.upload_comments for select to anon, authenticated using (true);
create policy comments_insert on public.upload_comments for insert to authenticated with check (user_id = auth.uid() and not is_banned());
create policy comments_delete on public.upload_comments for delete to authenticated using (user_id = auth.uid() or has_perm('manage_uploads'));

create policy reports_insert on public.reports for insert to authenticated with check (reporter_id = auth.uid() and not is_banned());
create policy reports_read on public.reports for select to authenticated using (reporter_id = auth.uid() or has_perm('manage_reports'));

create policy apps_insert on public.creator_applications for insert to authenticated with check (user_id = auth.uid() and status = 'pending' and not is_banned());
create policy apps_read on public.creator_applications for select to authenticated using (user_id = auth.uid() or has_perm('manage_creators'));

create policy conv_read on public.conversations for select to authenticated using (is_member(id));
create policy members_read on public.conversation_members for select to authenticated using (is_member(conversation_id));
create policy members_leave on public.conversation_members for delete to authenticated using (user_id = auth.uid());
create policy msgs_read on public.messages for select to authenticated using (is_member(conversation_id));
create policy msgs_insert on public.messages for insert to authenticated with check (sender_id = auth.uid() and can_post(conversation_id));

create policy notif_read on public.notifications for select to authenticated using (user_id = auth.uid());
create policy notif_update on public.notifications for update to authenticated using (user_id = auth.uid()) with check (user_id = auth.uid());
create policy notif_delete on public.notifications for delete to authenticated using (user_id = auth.uid());

create policy modlog_read on public.moderation_logs for select to authenticated
  using (has_perm('manage_reports') or has_perm('manage_uploads') or has_perm('ban'));

create policy disc_read on public.discussions for select to anon, authenticated using (true);
create policy disc_insert on public.discussions for insert to authenticated with check (author_id = auth.uid() and not is_banned());
create policy disc_delete on public.discussions for delete to authenticated using (author_id = auth.uid() or has_perm('manage_reports'));
create policy reply_read on public.discussion_replies for select to anon, authenticated using (true);
create policy reply_insert on public.discussion_replies for insert to authenticated with check (author_id = auth.uid() and not is_banned());
create policy reply_delete on public.discussion_replies for delete to authenticated using (author_id = auth.uid() or has_perm('manage_reports'));

-- ---------- storage ----------
insert into storage.buckets (id, name, public, file_size_limit) values
  ('avatars', 'avatars', true, 2097152),
  ('uploads', 'uploads', true, 209715200)
on conflict (id) do nothing;

create policy avatars_write on storage.objects for insert to authenticated
  with check (bucket_id = 'avatars' and (storage.foldername(name))[1] = auth.uid()::text);
create policy avatars_update on storage.objects for update to authenticated
  using (bucket_id = 'avatars' and (storage.foldername(name))[1] = auth.uid()::text);
create policy avatars_delete on storage.objects for delete to authenticated
  using (bucket_id = 'avatars' and (storage.foldername(name))[1] = auth.uid()::text);

create policy uploads_files_write on storage.objects for insert to authenticated
  with check (bucket_id = 'uploads' and (storage.foldername(name))[1] = auth.uid()::text and is_creator() and not is_banned());
create policy uploads_files_delete on storage.objects for delete to authenticated
  using (bucket_id = 'uploads' and ((storage.foldername(name))[1] = auth.uid()::text or has_perm('manage_uploads')));

-- ---------- realtime ----------
alter publication supabase_realtime add table public.messages, public.notifications, public.friendships;

-- ---------- bootstrap your first admin (run after you sign up) ----------
-- update public.profiles set role_id = (select id from public.roles where name = 'Admin') where lower(username) = lower('YOUR_USERNAME');
