#!/usr/bin/env bash
# Opens the finished launchers with an empty data folder and checks that they are still running after some seconds.
#   scripts/start-test.sh <linux binary> <windows exe>     ("-" skips one)
# 1.0.3 first went out with a Windows exe that crashed at every start: all tests passed, but nobody had opened it.
# The Windows exe can only be opened in WSL. Elsewhere this exits with 3 ("not tested").
set -euo pipefail
LINUX="$1"; WINDOWS="$2"

if [ "$LINUX" != "-" ]; then
  # without the Wayland variables, or WSL shows the window on the Windows desktop instead of the hidden display
  data="$(mktemp -d)"; code=0
  STCLIENT_DATA_DIR="$data" LIBGL_ALWAYS_SOFTWARE=1 timeout 12 env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET xvfb-run -a "$LINUX" >"$data/log" 2>&1 || code=$?
  [ "$code" = 124 ] || { echo "the Linux build does not stay open (exit $code):"; tail -5 "$data/log"; exit 1; }
  rm -rf "$data"
  echo "Linux build opens: OK"
fi

if [ "$WINDOWS" != "-" ]; then
  PS=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe
  [ -x "$PS" ] || { echo "the Windows build was NOT opened (no Windows here)"; exit 3; }
  tmp="$(wslpath "$(cd /mnt/c && "$PS" -NoProfile -Command '[IO.Path]::GetTempPath()' </dev/null | tr -d '\r')")"
  dir="$(mktemp -d "$tmp/stclient-start-XXXXXX")"; mkdir "$dir/data"
  cp "$WINDOWS" "$dir/start-test.exe"
  cat > "$dir/run.ps1" <<'PS1'
$env:STCLIENT_DATA_DIR = "$PSScriptRoot\data"
$p = Start-Process "$PSScriptRoot\start-test.exe" -PassThru; $null = $p.Handle
Start-Sleep 10; $p.Refresh()
if ($p.HasExited) { "the Windows build does not stay open (exit 0x{0:X8})" -f $p.ExitCode; exit 1 }
$ok = $p.Responding -and $p.MainWindowTitle -like 'STClient*'
$null = $p.CloseMainWindow(); if (-not $p.WaitForExit(6000)) { Stop-Process -Id $p.Id -Force }
if (-not $ok) { "the Windows build opened no working window"; exit 1 }
"Windows build opens: OK"
PS1
  code=0
  (cd /mnt/c && "$PS" -NoProfile -ExecutionPolicy Bypass -File "$(wslpath -w "$dir/run.ps1")" </dev/null | tr -d "\r") || code=$?
  sleep 1; rm -rf "$dir" || true
  exit "$code"
fi
