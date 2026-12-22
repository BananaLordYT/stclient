-- Migration 10: usernames may be up to 32 characters (was 20). Safe to run more than once.
alter table public.profiles drop constraint if exists profiles_username_check;
alter table public.profiles add constraint profiles_username_check check (username ~ '^[A-Za-z0-9_]{3,32}$');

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
