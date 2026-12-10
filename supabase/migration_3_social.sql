-- Migration 3: presence heartbeat for the Social tab. Run after migration 2.
create or replace function public.set_presence(new_status text, new_activity text default null) returns void
language sql security definer set search_path = public as $$
  update profiles
     set status = new_status, activity = left(new_activity, 60), last_seen = now()
   where id = auth.uid() and new_status in ('online', 'offline', 'away', 'playing')
$$;
