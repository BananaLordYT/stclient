# STClient: standing rules

STClient is a Rust/egui Minecraft launcher (`src/`, GUI in `src/bin/gui/`) with a Supabase backend (`supabase/`)
and an in-game Fabric mod, STClient Social (`mod/`, 17 version modules). GitHub: BananaLordYT/stclient, branch `main`.

## After every batch of changes: new version and builds
- Bump the version in `Cargo.toml` by one patch step (1.0.1 → 1.0.2 …), and the heading of `docs/COMPLETION_REPORT.md`
  together with a section listing the changes.
- Run the tests first: `cargo test --lib` and `cargo test --features gui --bin stclient-gui`.
- `bash scripts/release.sh "notes"` tests, builds the mod jars (and checks them with refcheck), builds Linux and Windows,
  fills `versions/` (Linux binary, .deb, Windows exe, Windows Setup) and writes signed updater files to `dist/vX.Y.Z/`.
  `PUBLISH=1` also creates the GitHub release. Publish only with the user's OK. "Upload everywhere" means: the release,
  a push to `main`, the Flatpak files and the website.
- Leave older files in `versions/` alone.
- Building by hand, if needed:
  - Linux: `cargo build --release --features gui --bins` → `target/release/stclient-gui`.
  - Windows (from Linux, mingw): `cargo build --release --features gui --bin stclient-gui --target x86_64-pc-windows-gnu`
    → `target/x86_64-pc-windows-gnu/release/stclient-gui.exe` (`build.rs` embeds `assets/icon.ico` with windres).
    This LTO build can take over 10 minutes: run it in the background.
  - The Windows Setup installer is built with NSIS `makensis` from `packaging/windows/installer.nsi`.
- After publishing: download every release file again and compare its SHA-256 with `dist/`; check the manifest's hashes;
  point `packaging/flatpak/io.github.BananaLordYT.STClient.yml` at the new Linux binary (url + sha256); add a `<release>`
  to the metainfo XML and validate it; commit and push.
- Releasing needs the Linux PC: the signing key (`~/.config/stclient/release-signing.key`), the CurseForge key, mingw,
  NSIS and dpkg live there. The in-game tests (`mod/test-backend/run-all.sh`) need Xvfb.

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
