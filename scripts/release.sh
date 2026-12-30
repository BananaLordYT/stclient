#!/usr/bin/env bash
# Builds a STClient release for Linux and Windows and prepares everything the in-app updater needs.
#
#   scripts/release.sh                 # build + test + sign; nothing is uploaded
#   scripts/release.sh "What changed"  # same, with release notes shown in the launcher
#   PUBLISH=1 scripts/release.sh "…"   # also creates the GitHub release (needs the gh CLI, logged in)
#
# Result:
#   versions/STClient Linux vX.Y.Z, versions/STClient Linux vX.Y.Z.deb,
#   versions/STClient Windows vX.Y.Z.exe, versions/STClient Windows Setup vX.Y.Z.exe (local copies)
#   dist/vX.Y.Z/  STClient-Linux-vX.Y.Z, STClient-Windows-vX.Y.Z.exe,
#                 STClient-Linux-vX.Y.Z.deb, STClient-Windows-Setup-vX.Y.Z.exe (installer, not in the manifest),
#                 stclient-manifest.json, stclient-manifest.json.sig,
#                 stclient-social-mc*.jar (the in-game Social mod, one per Minecraft version group)
#
# The GitHub release MUST be tagged vX.Y.Z and contain all these files, or launchers will not update
# (and Fabric instances won't get the Social mod).
# File names in dist/ have no spaces because GitHub renames spaces in uploaded files.
set -euo pipefail
cd "$(dirname "$0")/.."

NOTES="${1:-}"
REPO="${STCLIENT_REPO:-BananaLordYT/stclient}"
KEY="${STCLIENT_RELEASE_KEY:-$HOME/.config/stclient/release-signing.key}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
WIN_TARGET=x86_64-pc-windows-gnu
DIST="dist/v$VERSION"

[ -f "$KEY" ] || { echo "signing key not found: $KEY"; exit 2; }
echo "== STClient v$VERSION"

echo "== tests"
cargo test --lib --quiet
cargo test --features gui --bin stclient-gui --quiet

echo "== STClient Social mod (every Minecraft version group)"
# start clean: old jars left in a build folder (an older mod version, a renamed module) must never ship
rm -rf mod/dist mod/versions/*/build/libs "$DIST"; mkdir -p "$DIST"
(cd mod && ./gradlew -q :core:selfTest dist)
# every 26.x jar against every Minecraft release in its range (classes, methods, fields, mixin targets)
python3 mod/test-backend/refcheck.py
MOD_VERSION="$(sed -n 's/^mod_version=//p' mod/gradle.properties)"
MOD_JARS=()
MOD_ARGS=()
declare -A SEEN=()
for j in mod/dist/stclient-social-mc*.jar; do
  name="$(basename "$j")"
  case "$name" in *"-$MOD_VERSION.jar") ;; *) echo "unexpected mod jar $name (mod version is $MOD_VERSION)"; exit 1 ;; esac
  label="${name#stclient-social-mc}"; label="${label%-*.jar}"   # stclient-social-mc<label>-<mod version>.jar
  [ -z "${SEEN[$label]:-}" ] || { echo "two mod jars for Minecraft $label"; exit 1; }
  SEEN[$label]=1
  cp "$j" "$DIST/$name"
  MOD_JARS+=("$DIST/$name")
  MOD_ARGS+=("mod:$label:$DIST/$name")
done
[ "${#MOD_JARS[@]}" -ge 17 ] || { echo "expected 17 Social mod jars, got ${#MOD_JARS[@]}"; exit 1; }

echo "== Linux build"
cargo build --release --features gui --bins
echo "== Windows build (this one is slow)"
# Rust 1.101 stores thread data in a way that the mingw linker of Ubuntu 24.04 (binutils 2.41) gets wrong: that exe
# crashes at every start. 1.100.0 is the last good one with it; the start test below catches it if this changes.
WIN_RUST="${STCLIENT_WIN_RUST:-1.100.0}"
rustup toolchain install "$WIN_RUST" --profile minimal -t "$WIN_TARGET" >/dev/null 2>&1 || { echo "Rust $WIN_RUST is not available"; exit 2; }
WIN_DIR="target/win-$WIN_RUST"
cargo "+$WIN_RUST" build --release --features gui --bin stclient-gui --target "$WIN_TARGET" --target-dir "$WIN_DIR"
WIN_EXE="$PWD/$WIN_DIR/$WIN_TARGET/release/stclient-gui.exe"

echo "== opening the finished builds"
START=0; bash scripts/start-test.sh target/release/stclient-gui "$WIN_EXE" || START=$?
if [ "$START" = 3 ] && [ "${PUBLISH:-0}" = 1 ] && [ "${WINDOWS_TESTED:-0}" != 1 ]; then
  echo "open the Windows build on a Windows PC first, then publish with WINDOWS_TESTED=1"; exit 1
fi
[ "$START" = 0 ] || [ "$START" = 3 ] || exit 1

mkdir -p versions "$DIST"
cp target/release/stclient-gui "versions/STClient Linux v$VERSION"
cp "$WIN_EXE" "versions/STClient Windows v$VERSION.exe"
cp target/release/stclient-gui "$DIST/STClient-Linux-v$VERSION"
cp "$WIN_EXE" "$DIST/STClient-Windows-v$VERSION.exe"

echo "== .deb package"
DEB_ROOT="$(mktemp -d)"
chmod 755 "$DEB_ROOT"
install -Dm755 target/release/stclient-gui "$DEB_ROOT/usr/bin/stclient"
install -Dm644 assets/icon-256.png "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/stclient.png"
install -Dm644 assets/icon-64.png "$DEB_ROOT/usr/share/icons/hicolor/64x64/apps/stclient.png"
mkdir -p "$DEB_ROOT/usr/share/applications" "$DEB_ROOT/DEBIAN"
cat > "$DEB_ROOT/usr/share/applications/stclient.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=STClient
GenericName=Minecraft Launcher
Comment=Minecraft launcher with mods, a community Library and friends
Exec=stclient
Icon=stclient
Terminal=false
Categories=Game;
Keywords=minecraft;launcher;mods;
StartupWMClass=stclient
DESKTOP
cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: stclient
Version: $VERSION
Section: games
Priority: optional
Architecture: amd64
Depends: libc6 (>= 2.39), libgl1, libegl1, libxkbcommon0
Recommends: xdg-utils, xdg-desktop-portal
Installed-Size: $(du -sk "$DEB_ROOT/usr" | cut -f1)
Maintainer: STClient <https://stclient.run.place>
Homepage: https://stclient.run.place
Description: STClient Minecraft launcher
 Free Minecraft: Java Edition launcher for Linux: instances, Modrinth and
 CurseForge mods, a community Library, friends and chat.
CONTROL
chmod 755 "$DEB_ROOT/usr/share/applications"
chmod 644 "$DEB_ROOT/usr/share/applications/stclient.desktop"
fakeroot dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DIST/STClient-Linux-v$VERSION.deb" >/dev/null
rm -rf "$DEB_ROOT"
cp "$DIST/STClient-Linux-v$VERSION.deb" "versions/STClient Linux v$VERSION.deb"

echo "== Windows installer"
command -v makensis >/dev/null || { echo "the Windows installer needs NSIS: sudo apt install nsis"; exit 2; }
makensis -V2 -DVERSION="$VERSION" -DEXE="$WIN_EXE" \
  -DOUT="$PWD/$DIST/STClient-Windows-Setup-v$VERSION.exe" "$PWD/packaging/windows/installer.nsi"
cp "$DIST/STClient-Windows-Setup-v$VERSION.exe" "versions/STClient Windows Setup v$VERSION.exe"

echo "== signing the update manifest"
./target/release/stclient release prepare --key "$KEY" --repo "$REPO" --version "$VERSION" --notes "$NOTES" --out "$DIST" \
  "linux:x86_64:$DIST/STClient-Linux-v$VERSION" \
  "linux-deb:x86_64:$DIST/STClient-Linux-v$VERSION.deb" \
  "windows:x86_64:$DIST/STClient-Windows-v$VERSION.exe" \
  "${MOD_ARGS[@]}"

if [ "${PUBLISH:-0}" = "1" ]; then
  command -v gh >/dev/null || { echo "PUBLISH=1 needs the GitHub CLI (gh), logged in with: gh auth login"; exit 2; }
  gh release create "v$VERSION" -R "$REPO" --title "STClient v$VERSION" --notes "${NOTES:-STClient v$VERSION}" \
    "$DIST/STClient-Linux-v$VERSION" "$DIST/STClient-Linux-v$VERSION.deb" "$DIST/STClient-Windows-v$VERSION.exe" \
    "$DIST/STClient-Windows-Setup-v$VERSION.exe" \
    "$DIST/stclient-manifest.json" "$DIST/stclient-manifest.json.sig" "${MOD_JARS[@]}"
  echo "== published https://github.com/$REPO/releases/tag/v$VERSION"
else
  echo "== ready: upload all $(( 6 + ${#MOD_JARS[@]} )) files in $DIST to a GitHub release tagged v$VERSION"
  echo "   https://github.com/$REPO/releases/new?tag=v$VERSION"
fi
