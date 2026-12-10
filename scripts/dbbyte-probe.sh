#!/usr/bin/env bash
# DBByte file-type probe for STClient (Linux / macOS / Git Bash).
#
# Question it answers: does DBByte accept .jar and .zip uploads?
# It uploads tiny, harmless test files, reports the server's answer for each MIME type,
# then deletes whatever it uploaded. It never prints your API key.
#
#   export DBBYTE_API_KEY="dbk_..."          # needs Write + Delete permission
#   ./dbbyte-probe.sh
#
# Optional: DBBYTE_BUCKET (default stclient), DBBYTE_BASE_URL (default https://api.dbbyte.com)
# DRY_RUN=1 ./dbbyte-probe.sh   -> builds the test files and prints the requests, sends nothing.
set -u
BASE="${DBBYTE_BASE_URL:-https://api.dbbyte.com}"
BUCKET="${DBBYTE_BUCKET:-stclient}"
DRY="${DRY_RUN:-0}"

command -v curl >/dev/null 2>&1 || { echo "curl is required"; exit 2; }
if [ "$DRY" != "1" ] && [ -z "${DBBYTE_API_KEY:-}" ]; then
  echo "Set DBBYTE_API_KEY first:  export DBBYTE_API_KEY=your_key"; exit 2
fi

TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
TS="$(date +%s)"

# ---- build test files -------------------------------------------------------
make_archive() { # $1 = output path, $2 = zip | jar
  local out="$1" kind="$2" src="$TMP/src-$2"
  mkdir -p "$src"
  if [ "$kind" = jar ]; then
    mkdir -p "$src/META-INF"; printf 'Manifest-Version: 1.0\r\n\r\n' > "$src/META-INF/MANIFEST.MF"
  else
    printf 'hello from the STClient probe\n' > "$src/hello.txt"
  fi
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$src" "$out" <<'PY'
import os, sys, zipfile
src, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for root, _, files in os.walk(src):
        for f in files:
            p = os.path.join(root, f)
            z.write(p, os.path.relpath(p, src).replace(os.sep, "/"))
PY
  elif command -v zip >/dev/null 2>&1; then
    (cd "$src" && zip -qr "$out" .)
  else
    echo "need python3 or zip to build the test archives"; exit 2
  fi
}
printf 'STClient probe text file\n' > "$TMP/probe.txt"
make_archive "$TMP/probe.zip" zip
make_archive "$TMP/probe.jar" jar
for f in probe.zip probe.jar; do
  printf 'built %-10s %5s bytes, magic: ' "$f" "$(wc -c < "$TMP/$f" | tr -d ' ')"; head -c 4 "$TMP/$f" | od -An -c | tr -s ' '
done
echo

# ---- upload tests (verified route: POST /storage/{bucket}/upload, multipart "file", filename = object key)
CASES=(
  "control: .txt as text/plain|probe.txt|text/plain"
  ".zip as application/zip|probe.zip|application/zip"
  ".zip as application/x-zip-compressed|probe.zip|application/x-zip-compressed"
  ".zip as application/octet-stream|probe.zip|application/octet-stream"
  ".jar as application/java-archive|probe.jar|application/java-archive"
  ".jar as application/octet-stream|probe.jar|application/octet-stream"
)
n=0; ACCEPTED=(); RESULTS=()
for c in "${CASES[@]}"; do
  IFS='|' read -r label file mime <<<"$c"; n=$((n+1))
  key="stclient-probe-$TS-$n-$file"
  if [ "$DRY" = 1 ]; then
    echo "[dry] POST $BASE/storage/$BUCKET/upload  -F file=@$file;filename=$key;type=$mime   (Authorization: Bearer ****)"
    continue
  fi
  code="$(curl -sS -m 60 -o "$TMP/resp" -w '%{http_code}' -X POST \
          -H "Authorization: Bearer $DBBYTE_API_KEY" \
          -F "file=@$TMP/$file;filename=$key;type=$mime" \
          "$BASE/storage/$BUCKET/upload" 2>"$TMP/err")" || code="000"
  body="$(head -c 300 "$TMP/resp" 2>/dev/null | tr '\n\r' '  ')"; [ "$code" = 000 ] && body="$(head -c 200 "$TMP/err")"
  case "$code" in 2??) verdict="ACCEPTED"; ACCEPTED+=("$key");; *) verdict="REJECTED";; esac
  RESULTS+=("$verdict|$label|$code")
  printf '%-9s HTTP %-3s %s\n          %s\n' "$verdict" "$code" "$label" "$body"
done

# ---- signed-upload-link route (what the launcher would really use) ----------
# The JSON field names are NOT verified against DBByte's reference; the response tells us.
# Only the request is made (no file is sent). Signed URLs are redacted from the output.
if [ "$DRY" != 1 ]; then
  echo; echo "== signed upload link requests (no file is uploaded) =="
  for pair in "probe.jar|application/java-archive" "probe.zip|application/zip"; do
    IFS='|' read -r file mime <<<"$pair"; size="$(wc -c < "$TMP/$file" | tr -d ' ')"
    key="stclient-probe-$TS-url-$file"
    code="$(curl -sS -m 30 -o "$TMP/resp" -w '%{http_code}' -X POST \
            -H "Authorization: Bearer $DBBYTE_API_KEY" -H 'Content-Type: application/json' \
            -d "{\"name\":\"$key\",\"contentType\":\"$mime\",\"size\":$size}" \
            "$BASE/storage/$BUCKET/upload-url" 2>/dev/null)" || code="000"
    printf 'HTTP %-3s %s (%s)\n          %s\n' "$code" "$file" "$mime" \
      "$(head -c 300 "$TMP/resp" | tr '\n\r' '  ' | sed -E 's/"url" *: *"[^"]*"/"url":"<redacted>"/')"
  done
fi

# ---- cleanup: delete only the objects this run created ----------------------
if [ "$DRY" != 1 ] && [ "${#ACCEPTED[@]}" -gt 0 ]; then
  echo; echo "== cleanup =="
  for key in "${ACCEPTED[@]}"; do
    code="$(curl -sS -m 30 -o /dev/null -w '%{http_code}' -X DELETE -H "Authorization: Bearer $DBBYTE_API_KEY" "$BASE/storage/$BUCKET/delete/$key" 2>/dev/null)" || code="000"
    echo "delete $key -> HTTP $code"
  done
  echo "(If versioning is on, old versions may remain; check the DBByte dashboard.)"
fi

# ---- verdict ----------------------------------------------------------------
if [ "$DRY" != 1 ]; then
  echo; echo "== summary =="
  ctrl="no"; zipok="no"; jarok="no"
  for r in "${RESULTS[@]}"; do
    IFS='|' read -r v l c <<<"$r"
    [ "$v" = ACCEPTED ] || continue
    case "$l" in control*) ctrl=yes;; .zip*) zipok=yes;; .jar*) jarok=yes;; esac
  done
  echo "control .txt accepted: $ctrl   .zip accepted: $zipok   .jar accepted: $jarok"
  [ "$ctrl" = no ] && echo "!! Even the plain-text control failed: check the API key, its Write permission, the bucket name '$BUCKET' and the base URL before judging jar/zip."
fi
