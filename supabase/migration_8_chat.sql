-- =====================================================================
-- Migration 8: chat actions.
--
-- REVIEW BEFORE RUNNING. Run AFTER migration 7. Runs as one transaction: if anything fails,
-- nothing changes.
--
-- 1. Your own messages: edit (edit_message, marks edited_at) and delete (for everyone).
-- 2. Other people's messages: "delete for me" hides a message only for you (hide_message).
-- 3. Messages can be reported. Only members of the conversation can report its messages;
--    staff see the reported text in the Reports screen and can delete it (admin_remove_message).
-- 4. Groups: the creator can delete the group (delete_group). Members already can leave
--    (policy members_leave: delete your own membership row).
-- 5. Fix for Admin > People: opening a person failed.
-- =====================================================================
begin;

-- ---------------------------------------------------------------------
-- 1. Edit / delete your own messages
-- ---------------------------------------------------------------------
alter table public.messages add column if not exists edited_at timestamptz;

drop policy if exists msgs_delete_own on public.messages;
create policy msgs_delete_own on public.messages for delete to authenticated using (sender_id = auth.uid());

create or replace function public.edit_message(mid uuid, new_body text) returns void
language plpgsql security definer set search_path = public as $$
begin
  if new_body is null or char_length(trim(new_body)) not between 1 and 2000 then raise exception 'a message must be 1 to 2000 characters'; end if;
  update messages set body = trim(new_body), edited_at = now()
   where id = mid and sender_id = auth.uid() and not is_banned();
  if not found then raise exception 'you can only edit your own messages'; end if;
end $$;
revoke execute on function public.edit_message(uuid, text) from public, anon;
grant execute on function public.edit_message(uuid, text) to authenticated;

-- ---------------------------------------------------------------------
-- 2. Delete for me
-- ---------------------------------------------------------------------
create table if not exists public.message_hidden (
  user_id    uuid not null references public.profiles(id) on delete cascade,
  message_id uuid not null references public.messages(id) on delete cascade,
  created_at timestamptz not null default now(),
  primary key (user_id, message_id)
);
alter table public.message_hidden enable row level security;
drop policy if exists hidden_own on public.message_hidden;
create policy hidden_own on public.message_hidden for all to authenticated
  using (user_id = auth.uid()) with check (user_id = auth.uid());

create or replace function public.hide_message(mid uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not exists (select 1 from messages m where m.id = mid and is_member(m.conversation_id)) then raise exception 'message not found'; end if;
  insert into message_hidden (user_id, message_id) values (auth.uid(), mid) on conflict do nothing;
end $$;
revoke execute on function public.hide_message(uuid) from public, anon;
grant execute on function public.hide_message(uuid) to authenticated;

-- REPLACES msgs_read: messages you hid are not returned to you.
drop policy if exists msgs_read on public.messages;
create policy msgs_read on public.messages for select to authenticated
  using (is_member(conversation_id)
         and not exists (select 1 from message_hidden h where h.message_id = messages.id and h.user_id = auth.uid()));

-- ---------------------------------------------------------------------
-- 3. Reporting messages
-- ---------------------------------------------------------------------
alter table public.reports drop constraint if exists reports_target_type_check;
alter table public.reports add constraint reports_target_type_check check (target_type in ('upload','user','comment','library','message'));

-- Only members of the conversation can report one of its messages.
create or replace function public.check_message_report() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if new.target_type = 'message' and not exists (
       select 1 from messages m join conversation_members cm on cm.conversation_id = m.conversation_id
        where m.id::text = new.target_id and cm.user_id = new.reporter_id) then
    raise exception 'message not found';
  end if;
  return new;
end $$;
drop trigger if exists check_message_report on public.reports;
create trigger check_message_report before insert on public.reports for each row execute function public.check_message_report();

-- Staff delete a reported message (admins: any message).
create or replace function public.admin_remove_message(mid uuid, why text) returns void
language plpgsql security definer set search_path = public as $$
declare sender uuid; b text;
begin
  if not (is_admin() or (has_perm('manage_reports') and has_open_report('message', mid::text))) then raise exception 'forbidden'; end if;
  delete from messages where id = mid returning sender_id, left(body, 60) into sender, b;
  if sender is null then raise exception 'message not found'; end if;
  perform write_log('creation_deleted', sender, b, jsonb_build_object('reason', why, 'kind', 'message', 'id', mid));
end $$;
revoke execute on function public.admin_remove_message(uuid, text) from public, anon;
grant execute on function public.admin_remove_message(uuid, text) to authenticated;

-- REPLACES staff_reports: also describes reported messages (text and sender).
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
                when 'user' then (select username from profiles where id::text = r.target_id)
                when 'message' then (select left(body, 300) from messages where id::text = r.target_id) end,
             'creator_id', case r.target_type
                when 'library' then (select creator_id from library_instances where id::text = r.target_id)
                when 'upload' then (select creator_id from uploads where id::text = r.target_id)
                when 'user' then r.target_id::uuid
                when 'message' then (select sender_id from messages where id::text = r.target_id) end,
             'creator_name', case r.target_type
                when 'library' then (select p.username from library_instances l join profiles p on p.id = l.creator_id where l.id::text = r.target_id)
                when 'upload' then (select p.username from uploads u join profiles p on p.id = u.creator_id where u.id::text = r.target_id)
                when 'user' then (select username from profiles where id::text = r.target_id)
                when 'message' then (select p.username from messages m join profiles p on p.id = m.sender_id where m.id::text = r.target_id) end) as x
      from reports r join profiles rp on rp.id = r.reporter_id
     where r.status = 'open') t), '[]'::jsonb);
end $$;

-- ---------------------------------------------------------------------
-- 4. Groups: the creator deletes the group (members and messages go with it).
-- ---------------------------------------------------------------------
create or replace function public.delete_group(cid uuid) returns void
language plpgsql security definer set search_path = public as $$
begin
  delete from conversations where id = cid and is_group and created_by = auth.uid();
  if not found then raise exception 'only the group''s creator can delete it'; end if;
end $$;
revoke execute on function public.delete_group(uuid) from public, anon;
grant execute on function public.delete_group(uuid) to authenticated;

-- ---------------------------------------------------------------------
-- 5. Fix: Admin > People could not open a person ("column reference target is ambiguous":
--    the parameter has the same name as moderation_logs.target). REPLACES admin_person.
-- ---------------------------------------------------------------------
create or replace function public.admin_person(target uuid) returns jsonb
language plpgsql stable security definer set search_path = public as $$
#variable_conflict use_variable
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

commit;
