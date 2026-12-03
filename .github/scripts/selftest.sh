#!/usr/bin/env bash
# Self-test for the two CI guard scripts. Each fixture directory under
# .github/scripts/tests is run through its script: `*-good*` must pass and
# `*-bad-*` must fail. A guard that stops catching a form fails here.
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tests="${here}/tests"
failures=0
count=0

expect() { # expect pass|fail <label> <command...>
  local want="$1" label="$2"
  shift 2
  count=$((count + 1))
  if "$@" >/dev/null 2>&1; then got=pass; else got=fail; fi
  if [ "$got" = "$want" ]; then
    echo "ok   ${label} (${want})"
  else
    echo "FAIL ${label}: wanted ${want}, got ${got}"
    failures=$((failures + 1))
  fi
}

for dir in "${tests}"/pinned-*; do
  name="$(basename "$dir")"
  case "$name" in *-good*) want=pass ;; *) want=fail ;; esac
  expect "$want" "$name" bash "${here}/check-pinned-actions.sh" "$dir"
done

for dir in "${tests}"/gate-*; do
  name="$(basename "$dir")"
  case "$name" in *-good*) want=pass ;; *) want=fail ;; esac
  expect "$want" "$name" env WORKFLOWS_DIR="$dir" bash "${here}/check-gate-needs.sh"
done

echo "${count} case(s), ${failures} failure(s)."
[ "$count" -gt 0 ] && [ "$failures" -eq 0 ]
