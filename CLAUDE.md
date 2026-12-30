# STClient: standing rules

STClient is a Rust/egui Minecraft launcher (`src/`, GUI in `src/bin/gui/`) with a Supabase backend (`supabase/`)
and an in-game Fabric mod, STClient Social (`mod/`, 17 version modules). GitHub: BananaLordYT/stclient, branch `main`.

## After every batch of changes: new version and builds
- Bump the version in `Cargo.toml` by one patch step (1.0.1 → 1.0.2 …), and the heading of `docs/COMPLETION_REPORT.md`
  together with a section listing the changes.
- Run the tests first: `cargo test --lib` and `cargo test --features gui --bin stclient-gui`.
- `bash scripts/release.sh "notes"` tests, builds the mod jars (and checks them with refcheck), builds Linux and Windows,
  opens the finished launchers (`scripts/start-test.sh`; Windows only in WSL),
  fills `versions/` (Linux binary, .deb, Windows exe, Windows Setup) and writes signed updater files to `dist/vX.Y.Z/`.
  `PUBLISH=1` also creates the GitHub release. Publish only with the user's OK. "Upload everywhere" means: the release,
  a push to `main`, the Flatpak files and the website.
- Leave older files in `versions/` alone.
- Building by hand, if needed:
  - Linux: `cargo build --release --features gui --bins` → `target/release/stclient-gui`.
  - Windows (from Linux, mingw): `cargo build --release --features gui --bin stclient-gui --target x86_64-pc-windows-gnu`
    → `target/x86_64-pc-windows-gnu/release/stclient-gui.exe` (`build.rs` embeds `assets/icon.ico` with windres).
    This LTO build can take over 10 minutes: run it in the background.
  - Windows (on Windows): rustup with the `x86_64-pc-windows-gnu` toolchain, and WinLibs GCC (`winget install
    BrechtSanders.WinLibs.POSIX.UCRT`) in PATH, then the same `cargo` commands. For testing; releases are built in Linux (WSL on this PC, or the Linux PC).
  - The Windows Setup installer is built with NSIS `makensis` from `packaging/windows/installer.nsi`.
- After publishing: download every release file again and compare its SHA-256 with `dist/`; check the manifest's hashes;
  point `packaging/flatpak/io.github.BananaLordYT.STClient.yml` at the new Linux binary (url + sha256); add a `<release>`
  to the metainfo XML and validate it; commit and push.
- Releasing from the Linux PC: the signing key (`~/.config/stclient/release-signing.key`), the CurseForge key, mingw,
  NSIS and dpkg live there. The in-game tests (`mod/test-backend/run-all.sh`) need Xvfb.
- Or from the Windows PC, in WSL (`Ubuntu-24.04`, user `st`, set up 2026-12-29): all build tools, JDK 21 and 25, Xvfb and `gh` are
  installed there, and the build copy is `~/stclient` (bring it up to date with `main` first). Start it with
  `wsl -d Ubuntu-24.04 -u st`. The signing key is in `C:\Users\user\.config\stclient\` (pass it with `STCLIENT_RELEASE_KEY=/mnt/c/Users/user/.config/stclient/release-signing.key`) and `gh` is signed in. Two in-game tests can run at once from
  separate copies of `mod/`, each with its own display and backend port.

## Committing
- Each evening the day's work is committed locally (a scheduled task at 23:30 on the Linux PC; no push).
- Never commit `versions/`, `dist/`, `target/`, `supabase/.temp/`, `.claude/settings.local.json` or any secret
  (signing key, B2/service keys, CurseForge key). Paths the user names as "don't commit" go in `.git-daily-exclude`
  (one per line).
- Before pushing to the public repo, scan the outgoing changes for secrets.

## Safety
- Never print secrets or the user's email. Passwords and sign-ins are left to the user; tests use only the fake
  backend's test account.
- The Flathub submission is the user's to do.

---

# Project knowledge (everything learned while building it)

## Layout
- Launcher library: `src/` — `auth.rs` (Microsoft sign-in), `community.rs` (Supabase REST/RPC/functions client,
  uploads, library, social, admin), `library.rs` (publish/install community instances), `mods.rs` (Modrinth/CurseForge),
  `detect.rs` (what an uploaded file is: kind, loaders, Minecraft versions; `PACK_FORMATS` needs new releases),
  `migrate.rs` (+ `migrate/tests.rs`, "Copy to New Version"), `social_mod.rs` (adds the in-game mod at every launch),
  `instance.rs`, `launch.rs`, `loader.rs`, `install.rs`, `java.rs`, `updater.rs` (signed self-update), `shared.rs`
  (Shared Storage), `realtime.rs`, `archive.rs`, `discord.rs`, `skin.rs`, `crash.rs`, `device.rs`.
- GUI: `src/bin/gui/main.rs` (App), pages in `src/bin/gui/pages/` (home, instances, game, content, library, social,
  settings, admin, migrate, storage, likes, terms), tests in `src/bin/gui/tests.rs` (layout/overlap checks over every page).
- Backend: `supabase/schema.sql` + numbered migrations (`migration_2` … `migration_10_username_32.sql`, all run by the
  user), Edge Functions in `supabase/functions/` (account-register, cf-proxy, device-check, file-*, mc-login,
  upload-init, upload-complete). Files live in Backblaze B2 behind presigned URLs. Project ref `yfnlozbmbbmiteomvycf`.
  Deploy a function: `npx supabase@latest functions deploy <name> --no-verify-jwt --use-api --project-ref yfnlozbmbbmiteomvycf`
  (the user runs it; it does not touch accounts).
- Website: `Desktop\stclient_site` on the Windows PC (not in this repo; the Linux PC's copy is out of date), deployed with `npx --no-install surge . stclient.run.place`.
  Download buttons read the latest GitHub release at load time (`st-latest.js`), so a release needs no website deploy.
  `st-chat.js` is the web chat; usernames 3–32 characters.
- Packaging: `packaging/flatpak/` (yml + metainfo), `packaging/windows/installer.nsi`.

## Facts and decisions
- Microsoft client id (public, built in as the default): `3977b794-a71a-42d9-9fa5-8628865e3bb9`. Order: env var,
  then `config.json` `ms_client_id`, then the default.
- Discord application id (public, built in, `src/discord.rs`): `1587571619075981517`. The status logo is the website's `stclient.png`.
- The Supabase publishable key and the Microsoft public client id may be in code; nothing else secret may.
- Usernames are 3–32 characters (`[A-Za-z0-9_]`), enforced in the DB, the register function, the GUI and the website.
- The Social mod is off while no STClient account is signed in (`App::social_mod_on`), and can be switched off in
  Settings. It is hidden from mod lists, exports, publishing and migration (`social_mod::is_ours` / `is_ours_rel`).
- The mod list cache is per launcher version: `cache/social-mod/<CURRENT>`.
- Signed out, the mod shows "sign in in the STClient launcher" (no password ever typed in Minecraft). While a game runs,
  the launcher writes a 25-minute token to `<game>/config/stclient/launcher-session.json` (refreshed every 5 minutes,
  removed on exit or sign-out, written at once on sign-in).
- Admin → People lists every account (newest first) with a filter box.

- Forge/NeoForge: the official installer runs headless (`src/loader.rs`); its last failure is in
  `cache/installers/*.failed.log`. To test without touching real data: `STCLIENT_DATA_DIR=<empty folder> stclient instance
  create T 1.18.2`, `… instance loader T forge`, `… launch T --offline` (the CLI, `cargo build --bin stclient`).
- Real modpack check: `STCLIENT_DATA_DIR=<empty folder> STCLIENT_TEST_PACK=<file.mrpack> cargo test --lib live_two_imports --
  --ignored --nocapture` imports it twice at once and compares the files.

## The in-game mod (`mod/`)
- `core` (Java 8, Gson: Social state, Api, Session, Http), `ui` (immediate-mode toolkit: Im, TextField, SocialUi,
  Overlay pop-ups, SelfTest, TitleLayout), and Loom modules in `mod/versions/<module>` sharing `versions/common.gradle`
  (auto-discovered). `mod_version` in `mod/gradle.properties` (1.0.2). Jar labels: 26.4, 26.3, 26.2, 26.1,
  1.21.9-1.21.11, 1.21.6-1.21.8, 1.21.5, 1.21.2-1.21.4, 1.21-1.21.1, 1.20.5-1.20.6, 1.20.2-1.20.4, 1.20-1.20.1,
  1.19.3-1.19.4, 1.19-1.19.2, 1.17-1.18.2, 1.16-1.16.5, 1.14.4-1.15.2. `RANGES` in `src/social_mod.rs` maps versions to jars.
- Every mixin handler is wrapped: `if (Social.broken) return; try { … } catch (Throwable t) { Social.failed(t); }`
  so a mismatch disables the mod instead of crashing Minecraft.
- Mixins: TitleScreen (STClient icon button in vanilla's icon row, kept symmetrical; badge), PauseScreen (button left of
  "Back to Game"), Gui/Hud (pop-ups over gameplay), Minecraft.tick, Toast (reports how far vanilla toasts reach, so our
  pop-ups stack below them; `require = 0`).
- Version differences that matter:
  - 26.1: `GuiGraphicsExtractor`, `extractRenderState`, `mc.screen`/`setScreen`.
  - 26.2+: `mc.gui.screen()`/`setScreen()`, `Hud.isHidden()`; opening links differs (26.2 `Util.getPlatform().openUri`,
    26.3 `Blaze3D.openUri`, reflection covers both).
  - 26.3+: `RenderPipeline` moved to `com.mojang.renderpearl` (26.2 and 26.3 jars are not interchangeable); key codes are
    SDL scancodes and the mouse buttons are SDL (left 1, middle 2, right 3); `McScreen` translates both (`uiKey`,
    `uiMods`, `uiButton`).
  - All 26.x: text input is gated; the screen calls `minecraft.onTextInputFocusChange(this, true/false)`.
  - 26.4.1: `KeyEvent(int,int,int,boolean)`.
  - Toasts: `ToastComponent$ToastInstance` up to 1.21.1 (array slots up to 1.18, `index`/`slotCount` from 1.19),
    `ToastManager$ToastInstance` from 1.21.2 (`firstSlotIndex`/`occupiedSlotCount`, `extractRenderState` on 26.x).
- Checks: `python3 mod/test-backend/refcheck.py` verifies each 26.x jar against every Minecraft release in its range
  (classes, methods, fields, mixin targets) using Mojang's own jars.
- In-game self-test (Linux, Xvfb): `bash mod/test-backend/run-all.sh <modules…>` (or `run-selftest.sh <module> :7`)
  against `fake_supabase.py` on port 8791 (core unit test uses 8793). Reports in `mod/run/selftest/<module>/`.
  It types, clicks and presses keys through Minecraft's real input, presses every button, checks × and Esc, signs out,
  plays a singleplayer world on 26.3 and 1.20.1 (pop-up under a vanilla toast, pause button, ×). With Mod Menu:
  `MODMENU=21.0.3:0.170.0+26.3 MODMENU_STYLE=icon …run-selftest.sh 26.3`,
  `MODMENU=7.2.2:0.92.13+1.20.1 MODMENU_STYLE=classic …run-selftest.sh 1.20.1`.
  The display renders in software, so the singleplayer versions take ~15 minutes; checks count frames, not time.
  Fake backend test account: `tester` / `test-password-1` (fake only).
- Open a visible test game: `DISPLAY=:0 ./gradlew :26.3:runClient` from `mod/` (remove `run/26.3/config/stclient/
  launcher-session.json` first so it is not signed in to the fake backend).

## Release history
- 0.11.0 deleted (bad); 0.11.1; 1.0.0 (first stable, source public); 1.0.1 (2026-12-23: 26.3 crash fix, built-in
  Microsoft sign-in, mod off while signed out, typing and clicks on 26.x, sign in through the launcher, pop-ups below
  vanilla toasts, Admin People list); 1.0.2 never published; 1.0.3 (2026-12-30, the first one released from the Windows PC; its Windows files were
  replaced the same day: built with Rust 1.101 and the binutils 2.41 linker they crashed at every start, so release.sh builds Windows with Rust 1.100.0). Older releases stay up.

## Working with the user
- They write short messages; act on them without long back-and-forth, then report plainly.
- "done?" means: report what passed and what is still running, with times.
- They want things uploaded everywhere when a batch is finished, and tested on real Minecraft first (testing down to
  1.20.x is enough; Mod Menu checks on one icon-row version and one big-"Mods"-button version).
- Stop only processes you started. Don't play sound in tests (`ALSOFT_DRIVERS=null SDL_AUDIODRIVER=dummy`).

## Open work (asked for on 2026-12-28)
1. (Done 2026-12-28: the website 404 page. The current website folder is `Desktop\stclient_site` on the Windows PC; the Linux PC's copy is out of date, do not publish it.)
2. (Done 2026-12-30: 1.0.3 released, including 1.0.2 and the community uploads work.)
