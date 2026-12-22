# STClient vs. the Modrinth App: audit and plan (December 2026)

How STClient compares with the Modrinth App, the most polished open launcher, and what to do next.
Priorities: **P0** = broken or embarrassing, **P1** = clearly missing for players, **P2** = polish.

## Where STClient is already ahead

- **Social built in**: friends, presence, Discord-style DMs and groups, and now in-game chat through the
  STClient Social mod (every Minecraft release from 1.14.4 to 26.4). The Modrinth App has no social features.
- **Imports from every launcher** (Prism/MultiMC, ATLauncher, GDLauncher, CurseForge, official, FastClient,
  unknown folders), copying only and never touching the originals.
- **Shared Storage** across instances (worlds, screenshots, resource packs), with links and repair.
- **Copy to New Version** wizard with compatibility checks for every mod.
- **Crash analysis** that names missing dependencies and offers to install them.
- **Signed updates**: Ed25519-signed manifest + SHA-256 on every download, with rollback if a new build fails to start.
- **Both stores**: Modrinth and CurseForge search in one list.

## Parity: already there

Instances with Fabric/Quilt/Forge/NeoForge, mod/resource pack/shader browsing with filters, mod updates,
enable/disable, parallel hash-checked downloads, Java auto-download per version, backups and restore,
ZIP export/import, skins, playtime, quick play into a server or world, live game log, Discord status.

## Findings and plan

| # | Area | Finding | Priority | Status |
|---|------|---------|----------|--------|
| 1 | Cross-platform | On Windows every Java start (game, Java version check, Forge installer) opened a console window. | P0 | **Fixed in 0.11.0** |
| 2 | UI/UX | At the smallest window size (860×560) pages ran off the right edge: settings tabs, Java/Shared Storage/Updates/Accounts settings, admin pages, instance Overview/Backups, the game log toolbar, the live log window, group-chat member pictures. | P0 | **Fixed in 0.11.0**, and the GUI test now fails on anything cut off at the window edge |
| 3 | Modpacks | A Modrinth `.mrpack` file could not be imported as an instance (the Modrinth App's core flow). | P1 | **Fixed in 0.11.0**: Instances → Import → "Import a Modrinth pack". Files come only from the .mrpack allow-listed hosts, are SHA-1 checked, server-only files are skipped, overrides are filtered |
| 4 | Social in game | No way to see messages while playing. | P1 | **Fixed in 0.11.0**: STClient Social mod, added to Fabric/Quilt instances automatically (Social → Privacy → "In Minecraft") |
| 5 | Modpacks | Installing a modpack straight from Modrinth search (not just a downloaded .mrpack). | P1 | Next: reuse `mrpack::import` after downloading the chosen version |
| 6 | Modpacks | Exporting an instance as `.mrpack` (ZIP export exists). | P2 | Next |
| 7 | Performance | Instance list re-reads every instance folder for counts on some frames; fine below ~100 instances. | P2 | Cache counts per refresh |
| 8 | Reliability | ~~The Social mod for Minecraft 26.1–26.3 is not built.~~ | P2 | **Fixed in 0.11.1** (26.1 and 26.2–26.3 modules) |
| 9 | Cross-platform | macOS builds are not produced (the code compiles for it; no signing/notarisation). | P2 | Needs an Apple developer account |
| 10 | Security | The launcher hands the game a short-lived STClient token (`config/stclient/launcher-session.json`, owner-only permissions, deleted when the game exits). Passwords are never stored by the mod. | — | Reviewed, OK |

## Rules followed

No rewrites, no new dependencies, no hardcoded secrets (the Supabase publishable key is public by design),
every change built and tested (`cargo test`, the GUI layout tests and the in-game self-test per Minecraft version).
