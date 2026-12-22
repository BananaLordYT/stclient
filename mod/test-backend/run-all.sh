#!/usr/bin/env bash
# Runs the in-game self-test for every version module, one after another.
cd "$(dirname "$0")/.."
for m in "$@"; do
  echo "=== $m"
  timeout 1500 test-backend/run-selftest.sh "$m" :7 | grep -E "^(FAIL|ALL PASSED|[0-9]+ FAILED)|no report" | head -20
done
