#!/usr/bin/env bash
# Fails when a job in ci.yml is missing from the `needs` list of `ci-gate`
# (or when `needs` names a job that does not exist), so a new job cannot
# slip past the one required check (D38).
set -euo pipefail

file="${1:-.github/workflows/ci.yml}"

jobs="$(awk '
  /^jobs:/ { in_jobs = 1; next }
  in_jobs && /^[^ #]/ { in_jobs = 0 }
  in_jobs && /^  [A-Za-z0-9_-]+:/ { sub(/^  /, ""); sub(/:.*/, ""); print }
' "$file" | grep -vx 'ci-gate' | sort)"

needs="$(grep -E '^    needs: \[' "$file" | sed 's/.*\[\(.*\)\].*/\1/' | tr ',' '\n' | tr -d ' ' | sort)"

if [ -z "$jobs" ] || [ -z "$needs" ]; then
  echo "::error::could not read the job list or the ci-gate needs list from ${file}"
  exit 1
fi

if [ "$jobs" != "$needs" ]; then
  echo "::error file=${file}::ci-gate needs does not match the jobs in the workflow"
  echo "jobs:"; echo "$jobs"
  echo "needs:"; echo "$needs"
  exit 1
fi
echo "ci-gate needs every job: $(echo "$jobs" | tr '\n' ' ')"
