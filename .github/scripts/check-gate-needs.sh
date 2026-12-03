#!/usr/bin/env bash
# Guards the one required check (D38). Fails when:
#   1. a job in ci.yml is missing from the `needs` list of `ci-gate`, or
#      `needs` names a job that does not exist;
#   2. ci.yml contains `continue-on-error` set to anything but false, which
#      would let a failed job look green to ci-gate;
#   3. .github/workflows holds a workflow other than ci.yml that is not
#      allow-listed below (a second workflow would sit outside ci-gate).
#
# `needs` is read from the ci-gate job block only. Both the single-line form
# (`needs: [a, b]`) and the block-list form (`needs:` then `- a` lines) work.
set -euo pipefail

workflows_dir="${WORKFLOWS_DIR:-.github/workflows}"
file="${1:-${workflows_dir}/ci.yml}"

# Other workflow files that may exist next to ci.yml, each with a reason.
# Format: "file name|reason".
allowed_workflows=(
  'release.yml|Publishes the scanned image only after a successful protected-main ci run (SW-022).'
)

fail=0

# 3. No unlisted workflow files.
shopt -s nullglob
for f in "${workflows_dir}"/*.yml "${workflows_dir}"/*.yaml; do
  name="$(basename "$f")"
  [ "$name" = "$(basename "$file")" ] && continue
  ok=0
  for entry in "${allowed_workflows[@]}"; do
    [ "${entry%%|*}" = "$name" ] && ok=1
  done
  if [ "$ok" -eq 0 ]; then
    echo "::error file=${f}::workflow not allow-listed in check-gate-needs.sh; its jobs would sit outside ci-gate"
    fail=1
  fi
done

# 2. No continue-on-error other than false.
if grep -nE 'continue-on-error:[[:space:]]*["'"'"']?[^f[:space:]#]' "$file" >/dev/null; then
  echo "::error file=${file}::continue-on-error is not allowed; a failed job must fail ci-gate"
  grep -nE 'continue-on-error:' "$file" || true
  fail=1
fi

# 1. Job list versus the ci-gate needs list.
jobs="$(awk '
  /^jobs:/ { in_jobs = 1; next }
  in_jobs && /^[^ #]/ { in_jobs = 0 }
  in_jobs && /^  [A-Za-z0-9_-]+:/ { sub(/^  /, ""); sub(/:.*/, ""); print }
' "$file" | grep -vx 'ci-gate' | sort -u || true)"

needs="$(awk '
  /^  ci-gate:/ { in_gate = 1; next }
  in_gate && /^  [A-Za-z0-9_-]+:/ { in_gate = 0 }
  in_gate && /^    needs:/ {
    line = $0
    if (line ~ /\[/) {
      sub(/.*\[/, "", line); sub(/\].*/, "", line); gsub(/[ ,]+/, "\n", line); print line
    } else { in_list = 1 }
    next
  }
  in_gate && in_list && /^      - / { sub(/^      - /, ""); sub(/[ #].*/, ""); print; next }
  in_gate && in_list && !/^      - / { in_list = 0 }
' "$file" | sed '/^$/d' | sort -u || true)"

if [ -z "$jobs" ] || [ -z "$needs" ]; then
  echo "::error file=${file}::could not read the job list or the ci-gate needs list"
  exit 1
fi

if [ "$jobs" != "$needs" ]; then
  echo "::error file=${file}::ci-gate needs does not match the jobs in the workflow"
  echo "jobs:"; echo "$jobs"
  echo "needs:"; echo "$needs"
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "ci-gate needs every job: $(echo "$jobs" | tr '\n' ' ')"
