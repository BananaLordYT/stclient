# STClient 1.0.3 — completion report

This is the state of the work, what was checked and how, and what still has to be done
outside the code (deploying the backend, publishing a release).

## What is built

### Launcher core (Rust library, used by the GUI and the CLI)
- **Accounts**: Microsoft accounts (unchanged), new **local accounts** for offline play, and an offline
  fallback that launches with the cached Microsoft identity when there is no internet.
- **Importer** (`src/importer.rs`): scans `%APPDATA%` on Windows and the home folder on Linux (hidden and
  visible folders, depth-limited, never the whole disk). Reads Prism/MultiMC/PolyMC, the official launcher,
  FastClient, CurseForge, ATLauncher, GDLauncher and OneClient metadata, and recognises unknown launchers
  by folder structure ("Detected Minecraft Launchers"). Copies mods, resource packs, shaders, configs,
  worlds, screenshots and the rest; never modifies the source; explains problems per instance.
- **Instances**: rename, duplicate, delete, export as ZIP, import ZIP, custom banner (PNG/JPEG, checked),
  icon choice, import origin and Library origin.
- **Safe archives** (`src/archive.rs`): extraction with path-traversal, symlink and size checks; ZIP writing
  via a temporary file.
- **Updater** (`src/updater.rs`): GitHub Releases, semver comparison, OS/architecture selection, an
  Ed25519-signed manifest plus SHA-256 per file, resumable downloads, staged install ("Restart now" or on
  next start), and automatic rollback after three failed starts. The working install is only replaced after
  verification.
- **Community API**: username + password STClient accounts (no email), device checks, Backblaze B2 uploads
  through signed URLs, complete Library instances split into ≤50 MB parts, profiles, social counts,
  notifications, and all administration calls.
- **Progress registry** shared by downloads, installs, imports, exports and uploads.

### Desktop GUI (`src/bin/gui/`, rewritten into modules)
- Custom title bar (no OS decorations) with pixel-art minimise/maximise/close, drag to move, double-click to
  maximise, resize from every edge and corner.
- Navigation on the Left (default), Right, Top or Bottom, saved. With Top navigation, each section's tabs
  move to the bottom of the content area.
- Themes System (default) / Light / Dark, primary and secondary colours with presets, fonts Default /
  Minecraft (built in) / Minecraftia (if installed or imported) / any uploaded TTF/OTF, block-letter "STCLIENT" title, compact
  mode, background image with panel opacity (kept from 0.2), animations that can be switched off.
- First-run wizard: STClient log in / register (Forgot password → Discord), Microsoft or local Minecraft
  account, first instance (recommended Library instance, create, Library, import), done. It is not shown
  again unless re-run from Settings → Advanced; existing 0.2 installs skip it.
- Home: banner hero with PLAY, instance picker, recent instances, account card with the skin face,
  update-ready card (Restart now / Later), owner announcement, running tasks.
- Instances: cards with custom or generated banners (42 pixel-art icons, banners generated from the
  version and loader), left-click / three-dot / right-click menu (play, details, select, rename, duplicate,
  export ZIP, change banner, change icon, open folder, delete with confirmation), details page (overview,
  mods with enable/disable, resource packs, shaders, worlds and folders, memory/Java/JVM/loader settings),
  create page, import page.
- Content (replaces Mods): Mods, Resource Packs, Shaders and Community uploads tabs; Modrinth, CurseForge
  or both (default both); search, categories, compatibility badges, "only compatible", details panel,
  install into any instance with dependency and duplicate checks.
- Library: banner cards, details, one-click full install, report; Create flow (instance, folder or modpack
  file; image or solid-colour banner; name, description, version, loader; publish). Offline shows
  "No internet connection."
- Social (STClient accounts only): friends and requests, direct and group messages, notifications with
  read state, discussions, public profiles (picture, banner, About me, custom status, online/last seen),
  profile editing, privacy (who can message me; who can send friend requests). Unread messages and pending
  requests show as badges on the navigation.
- Admin (shown to staff only; the server re-checks everything): Dashboard, People (username suggestions,
  full profile, creations with edit/delete, activity log, ban/unban, kick, device ban, suspend creator with
  reason, unsuspend, role assignment for the owner — every action asks for confirmation), Reports,
  Applications (Previously suspended / Permanently suspended badges, reject reason required), Roles and
  System Settings (owner only), Logs (owner-only deletion).

### Backend (`supabase/`)
- `migration_5a_platform.sql` + `migration_5b_platform.sql` (additive, one transaction each): Owner role, Moderator = reports only, append-only
  audit log with summaries, device bans, kicks, creator suspensions (second = permanent), applications with
  reasons, profile fields, privacy settings, social counts, notifications, Library parts and banners,
  system settings. Role management (roles table and role assignment) is owner-only, and roles / creator
  status can only change through the logged admin functions.
- Edge functions use **Backblaze B2** (bucket `stclient-files`, `s3.eu-central-003.backblazeb2.com`,
  private, signed URLs, 50 MB per file). New: `account-register`, `device-check`. No secret is in the
  launcher; it only has the Supabase publishable key.

## How it was checked
- `cargo build --release --features gui --bins`: GUI and CLI build with no warnings (Linux x86_64).
- `cargo test --lib`: core unit tests (archive safety, importer parsing, updater semver/signature, device id).
- `cargo test --features gui --bin stclient-gui`: headless UI tests render every section, tab, dialog and
  overlay with sample data in all four navigation positions and in light/dark themes; the wizard steps; the
  upgrade path from a 0.2 `gui.json`; icon/banner generation. (These caught and fixed a toast animation
  crash.)
- CLI against real data: `import scan` found Prism Launcher (6 instances), FastClient and OneClient on this
  machine; importing Prism's "Create" copied 38 MB and left the 7,373 source files unchanged; export to ZIP,
  re-import from the ZIP and rename worked.
- GUI run on this machine with a separate data folder: wizard, Home, Instances (menu, icon picker, delete
  confirmation, details), Content (live Modrinth search with icons; a resource pack installed, recorded and
  shown as Installed), Library, Settings (light theme, top navigation with bottom tabs, background image,
  skin preview), a failed STClient login against the live auth server ("wrong username or password"), and
  the update check.

## Added after the first report
- **Logo**: the ST logo (`assets/`, made from `~/Pictures/stclient.png`) is the window/taskbar icon and the
  title-bar logo; `build.rs` embeds `assets/icon.ico` as the .exe icon when building on Windows.
- **Version banners** (`src/banners.rs`, `supabase/migration_6_version_banners.sql`, `file-url`): admins and the
  owner manage a banner per Minecraft version in **Admin → Version banners** (upload/change image, rename,
  remove, add a version; every change is logged). Instances use the entry of their release line (1.21.4 → 1.21,
  1.21.11 → its own entry, 1.8.9 → 1.8), else the generated landscape. Images are stored in B2 and cached
  locally, so they also show offline. The migration pre-fills the 12 update names without images; the images
  must be uploaded through the tab (they were pasted in chat, not provided as files).
- **Owner lock** (`supabase/migration_7_owner_lock_default_library.sql`, `OWNER_USERNAME` in
  `src/bin/gui/main.rs`): only the STClient account `BananaLordCool` can be Owner. The database ignores the
  owner permission on any other account and refuses to give it to anyone else. The old local-account admin
  preview is removed.
- **Library**: Default and Community subtabs for everyone; admins also get "Manage defaults" (publish straight
  into Default, or move entries in/out, logged). Needs migration 7 (`library_instances.is_default`).
- **Microsoft sign-in**: redirect back to `http://127.0.0.1:<port>` (registered in Azure as `http://127.0.0.1`), `consumers` tenant,
  Cancel button and the sign-in link while waiting, step-by-step error messages (a 403 from Minecraft means
  the Azure app id is not approved for the Minecraft API yet).
- **Kill**: while a game runs, Play turns into a red Kill button (nav, Home, instance page) that asks first.
- Not verified: migration 6 not run; the Admin tab's upload/save/remove calls were not run against the server.

## 0.11.0: in-game Social mod, modpacks, layout and Windows fixes
- **STClient Social mod** (`mod/`, Fabric, no Fabric API needed): one build per Minecraft version group from
  1.14.4 to 1.21.11 plus 26.4 (14 jars). STClient button right under Realms on the title screen (logo,
  unread badge with a short pulse, tooltip; a square logo button next to Realms when a big GUI scale leaves no
  room), a logo button in the pause menu, message pop-ups in game, and a full social screen: chats with
  history, timestamps and unread counts, friends with online status and requests, profiles, notification and
  privacy settings. Realtime through the same Supabase backend as the launcher; polling fallback; token
  refresh and reconnects with backoff; all network work off the render thread.
  Sign-in: the launcher hands the running game a short-lived token (`config/stclient/launcher-session.json`,
  owner-only, refreshed every 5 minutes, deleted when the game exits). Without the launcher, the mod signs in
  with username + password once and keeps only a refresh token; it never stores the password.
- **Launcher installs it**: Fabric/Quilt instances get the matching jar before they start
  (`src/social_mod.rs`). The jars are listed in the signed release manifest, so they get the same
  signature + SHA-256 checks as launcher updates. Switch: Social → Privacy → "In Minecraft".
- **Modrinth modpacks**: Instances → Import → "Import a Modrinth pack (.mrpack)" (`src/mrpack.rs`).
- **Windows**: Java (game, version checks, Forge installer) starts without a console window.
- **Layout**: nothing runs off the window at the smallest size any more (see `docs/LAUNCHER_AUDIT.md`), and
  the GUI test fails on any text, box or picture cut off at the window edge.
- Checked: `cargo test` (lib + GUI), the mod's core self-test against a fake backend, and an in-game self-test
  per Minecraft version (title screen at every GUI scale, the social screen at every scale and tab with
  text-overlap checks, sending a message, the badge counting a new message + friend request) on a hidden
  display with software OpenGL.
- Not checked: the pause-menu button and in-game pop-ups while inside a world (the self-test stays on the
  title screen); Minecraft 26.1–26.3 have no build yet; the Windows console change was compiled, not run on Windows.

## 1.0.3
- Instances: a click on an instance opens its details; the three dots (or a right-click) open the menu.
- Content search: word order, plurals and "pick up"/"pickup" no longer matter, and the closest names come first
  (`src/search.rs`). A project that is on both Modrinth and CurseForge is listed once, and counts as installed whichever
  site it was installed from. Projects that only share a name both stay.
- When a newer version is out, a small window asks "Update" or "Later" before the launcher opens (`update_prompt.rs`).
  Update downloads, verifies, installs and restarts; Later opens the launcher and asks again next time. Downloaded updates
  are no longer installed without asking. The start waits at most 4 seconds for GitHub; the Flatpak never asks.
- The "Minecraft" font (CraftronGaming, free) is built in as a choice in Settings; the default font is unchanged.
- The FAQ page is gone from the website; the installer's and the Flatpak's help links go to Discord.
- The update check also works when GitHub's hourly limit for a shared connection is used up.
- Website downloads are counted by the website itself (`migration_11_site_downloads.sql`, to be run by the owner), starting
  at 10 and without launcher updates; the launcher opens the download page with `?update=1`.
- Tab names no longer break in two, and a long data folder path no longer pushes Settings wider.
- Discord Rich Presence works: the Discord application ID was never filled in, so nothing was ever shown. The logo comes from
  the website, long names are shortened to Discord's limit, and the Minecraft version is shown next to the server.
- Tests no longer ask GitHub for updates (they used up its hourly limit).
- The mod checker (`refcheck.py`) no longer picks an old ASM library when both 9.6 and 9.10 are in the Gradle cache.
- In-game tests passed on 2026-12-30 on every version group from 1.20 to 26.4.1, and with Mod Menu on 26.3 and 1.20.1. The test
  script opens the window through EGL, which 26.4.1 needs on a hidden display.
- The Windows files were replaced on the day of the release: the first ones crashed at every start (Rust 1.101 with the older
  mingw linker in WSL). They are now built with Rust 1.100.0, and `scripts/release.sh` opens the finished launchers before signing.

## 1.0.2
- Community uploads: picking a file detects what it is (mod, resource pack, shader, modpack), its loaders and
  every Minecraft version it supports, and fills in the title, version and description (`src/detect.rs`).
  Everything can be changed before publishing. A file that is too big or of the wrong type is refused before uploading.
  Pack formats are translated with a built-in table (up to 26.4.1): add new Minecraft releases to `PACK_FORMATS`.
- "My uploads" for creators: edit the title, description, version number, Minecraft versions and loaders, or delete
  the upload. If publishing or saving fails, the dialog comes back with everything still in it.
- Browsing uploads: the description is one line, cut with "…", with the full text on hover; loaders are shown too.
- Admin → People → Edit keeps all Minecraft versions and loaders of an upload (it used to save only the first).
- Forge and NeoForge games start again: they stopped at once with "Module minecraft contains package …" because the
  vanilla jar was loaded a second time (`skip_vanilla_jar` in `src/launch.rs`).
- Installing Forge/NeoForge is reliable: the installer's libraries are downloaded by STClient first (checked and
  retried), a failed installer is tried again, and the error says why it failed and where the full log is.
- Forge/NeoForge get exactly the Java they need (1.18.2: Java 17, not a newer one); it is downloaded when missing.
- NeoForge for Minecraft 26.x is found (its versions are numbered 26.4.1.x, not 4.1.x).
- Importing a .mrpack twice at once no longer loses files: both imports used one temporary folder, so the one that ended
  first took the pack's own mods and settings away from the other, silently. Every import, publish and download now has
  its own temporary files, loaders are installed one at a time, a failed import removes only the instance it made, and
  bundled files that cannot be read are an error.
- Shared Storage on Windows: a folder link whose shared folder is gone can be repaired (it failed before).
- Builds and tests also run on Windows; the .exe icon is embedded when the project's folder name has spaces.

## 1.0.1
- Microsoft sign-in works out of the box: STClient's Azure app, approved by Microsoft for Minecraft,
  is built in as the default client ID (Settings → Advanced can still override it).
- The Social mod is off while no STClient account is signed in.
- Separate Social mod builds for 26.2 and 26.3 (26.3 moved RenderPipeline to com.mojang.renderpearl;
  the shared 26.2-26.3 jar crashed 26.3 on the title screen). Every 26.x jar is now checked against
  every Minecraft release in its range (classes, methods, fields, mixin targets).
- The Social mod list is cached per launcher version.
- Typing in the Social mod works on 26.x: the screen takes text input focus (26.1+), and 26.3+
  key codes (SDL) are translated, so Backspace, Delete, arrows, Enter and Ctrl+A/C/V/X work.
- The in-game self-test presses every button of every social view, types and signs in through
  Minecraft's real screen input, and checks typed characters reach the screen.
- Clicks work on 26.3+: those versions number the left mouse button 1 (SDL); the Social screen
  translates it, so its buttons (Sign in, Send, tabs...) answer a normal left-click again.
- Minecraft no longer asks for a password: signed out, the Social screen says to sign in in the
  STClient launcher, which hands the session to a running game as soon as you sign in.
- Message pop-ups stack below Minecraft's own toasts (advancements, recipes, tutorial) on every version.
- Admin → People lists everyone (newest first); the search box filters the list.
- The self-test also plays a singleplayer world (pop-up while playing, the pause-menu button, ×)
  and runs with Mod Menu installed (its icon button on 26.3, its big Mods button on 1.20.1).

## 1.0.0
First stable release: everything below (0.11.1 work) plus the source published on GitHub.

## 0.11.1: smaller title-screen button, 32-character usernames
- The Social mod's title-screen button is now a small square logo button in the row of vanilla's
  icon buttons (Language, Accessibility), kept symmetrical: on 26.x it is the last icon and the
  row is re-centered; on older versions (Language | Options | Quit | Accessibility) it sits in the
  middle, with Options and Quit each 12 px narrower so the row keeps its width. Mod version 1.0.1.
  In-game self-test on all 14 version groups checks: square, in the icon row, right next to its
  neighbour, row centered, no overlaps, on screen, at every GUI scale. Test runs are now silent.
- New mod builds for Minecraft 26.1 (26.1-26.1.2) and 26.2-26.3, so every release from 1.14.4 to
  26.4.1 is covered (16 jars). 26.1 renamed GuiGraphics/render to GuiGraphicsExtractor/extractRenderState;
  26.2 moved the screen and overlay to Minecraft.gui and the HUD to Hud.
- New pixel-art "ST orbit" emblem on the title-screen button and in the social screen.
- Copy to New Version also checks CurseForge: mods STClient installed from CurseForge are matched by
  their recorded project id and get the newest file for the target (CurseForge CDN only, SHA-1
  verified, CurseForge dependencies added by id); mods Modrinth does not know are searched on
  CurseForge by name and must be confirmed. (CurseForge's fingerprint lookup is a POST, which the
  STClient server proxy does not allow, so unrecorded CurseForge jars are matched by name.)
- The STClient Social mod is no longer listed with an instance's mods (Content, counts, Copy to New
  Version, ZIP export, Library publishing). It is checked at every launch and added or replaced
  when missing or different; the switch is in Settings → Advanced and on the Social page.
- Usernames can be 3-32 characters (was 20 in the launcher and backend, 16 in the mod and website
  chat). **Needs deploying:** run `supabase/migration_10_username_32.sql` in the SQL editor and
  redeploy the `account-register` function; until then the server still stops at 20.
  Local (offline) Minecraft names stay at 16, which is Minecraft's own limit.
- The v0.11.0 GitHub release was removed.

## Not verified / still to do
- **The backend changes are not deployed.** migrations 5a/5b have not been run (no database access
  from here, and it was not syntax-checked against a real Postgres). The new edge functions are not deployed
  and B2 keys are not set. Until then, registration, profiles, Social counts, Admin, Library publishing and
  file downloads will fail against the live project, and the launcher shows a background error for
  `system_settings`.
- **Social and Admin were not used against a real account**: only the headless rendering tests cover them.
- **Windows** was not built or run (the code paths for `%APPDATA%`, MachineGuid and the self-update rename
  are written for it but untested).
- **No GitHub release exists** for `BananaLordYT/stclient`, so a real update was never installed end to end;
  the update check currently reports "no release has been published".
- **Minecraft launching** was not re-tested in this round (the launch code is unchanged from 0.2 apart from
  the offline fallback).
- **Microsoft sign-in** uses STClient's own approved Azure app (`3977b794-a71a-42d9-9fa5-8628865e3bb9`)
  since 1.0.1; `ms_client_id` in `config.json` or `STCLIENT_MS_CLIENT_ID` still override it.
- **Minecraftia** is not bundled (third-party font); users import it once or install it system-wide.

## Deploying
1. Supabase SQL editor: run `supabase/migration_4_r2_storage.sql`, `migration_5a_platform.sql`, `migration_5b_platform.sql`, `migration_6_version_banners.sql` in that order, then the statement at the end of 5b to make your
   account the Owner.
2. Edge Functions → Secrets: `B2_KEY_ID`, `B2_APPLICATION_KEY` (and `CLEANUP_SECRET`); deploy the eight
   functions listed in `supabase/functions/README.md`.
3. Releases: the signing key is at `~/.config/stclient/release-signing.key` (keep it private and backed up;
   its public half is `release-pubkey.txt`, compiled into the launcher). Build both platforms, then run
   `stclient release prepare --key ~/.config/stclient/release-signing.key --version X.Y.Z linux:x86_64:target/release/stclient-gui windows:x86_64:path/to/stclient-gui.exe`
   and upload the binaries plus `dist/stclient-manifest.json` and `dist/stclient-manifest.json.sig` to a
   GitHub release tagged `vX.Y.Z`.
