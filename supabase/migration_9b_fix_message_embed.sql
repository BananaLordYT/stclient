-- Migration 9b: fixes "Could not embed because more than one relationship was found for 'messages' and 'profiles'".
--
-- message_hidden ("delete for me") links messages and profiles, so the API saw two ways to join
-- messages to profiles and refused launchers that ask for the sender. Pointing message_hidden.user_id
-- at auth.users instead (same ids, profiles.id is auth.users.id) leaves only the sender link.
-- Safe to run more than once.

alter table public.message_hidden drop constraint if exists message_hidden_user_id_fkey;
alter table public.message_hidden
  add constraint message_hidden_user_id_fkey foreign key (user_id) references auth.users(id) on delete cascade;

notify pgrst, 'reload schema';
