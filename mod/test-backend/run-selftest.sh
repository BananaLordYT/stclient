#!/usr/bin/env bash
# Runs the in-game self-test for one version module against the fake backend, on a hidden display.
# Usage: test-backend/run-selftest.sh <module> [display]   e.g. 1.21.11 :7
# With Mod Menu installed next to STClient Social (its little icon button or its big "Mods" button):
#   MODMENU=<modmenu version>:<fabric api version> MODMENU_STYLE=icon|classic test-backend/run-selftest.sh 26.3
set -euo pipefail
cd "$(dirname "$0")/.."
mod="$1"; disp="${2:-:7}"
out="$PWD/run/selftest/$mod${MODMENU:+-modmenu-${MODMENU_STYLE:-classic}}"
extra=()
if [ -n "${MODMENU:-}" ]; then
  extra=(-PwithModMenu="$MODMENU" -PwithModMenuFor="$mod")
  mkdir -p "run/$mod/config"
  printf '{"mods_button_style":"%s"}\n' "${MODMENU_STYLE:-classic}" > "run/$mod/config/modmenu.json"
else
  rm -f "run/$mod/config/modmenu.json"
fi
rm -rf "$out"; mkdir -p "$out" "run/$mod/config/stclient"
rm -f "run/$mod/config/stclient/session.json"
uid=$(python3 -c 'import uuid; print(uuid.uuid5(uuid.NAMESPACE_DNS, "st-tester"))')
exp=$(( $(date +%s) + 3600 ))
# what the launcher writes while it runs the game (fake token, only valid on the fake backend)
printf '{"access_token":"tok-test","expires_at":%s,"user_id":"%s","device_hash":""}' "$exp" "$uid" > "run/$mod/config/stclient/launcher-session.json"
# skip the first-run accessibility screen so the title screen shows
printf 'onboardAccessibility:false\nguiScale:0\npauseOnLostFocus:false\n' > "run/$mod/options.txt"
python3 test-backend/fake_supabase.py 8791 > "$out/backend.log" 2>&1 & fake=$!
trap 'kill $fake 2>/dev/null || true' EXIT
sleep 1
# EGL: on some Xvfb servers SDL finds no GLX visual, and 26.4+ refuses the software Vulkan that 26.3 falls back to
DISPLAY="$disp" SDL_VIDEODRIVER=x11 SDL_VIDEO_FORCE_EGL=1 SDL_VIDEO_X11_FORCE_EGL=1 ALSOFT_DRIVERS=null SDL_AUDIODRIVER=dummy ./gradlew -q ":$mod:runClient" \
  "${extra[@]}" -PtestArgs="-Dstclient.social.selftest=../selftest/${out##*/} -Dstclient.social.url=http://127.0.0.1:8791 -Dstclient.social.key=test-key" \
  -PtestProgramArgs="--width 1280 --height 960" > "$out/game.log" 2>&1 || true
cat "$out/report.txt" 2>/dev/null || { echo "no report; last log lines:"; tail -40 "$out/game.log"; }
