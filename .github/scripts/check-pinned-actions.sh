#!/usr/bin/env bash
# D39: every action and reusable workflow must be pinned to a full commit SHA,
# and every docker:// reference to an image digest. Local references (./...)
# are allowed. Exits 1 and lists each offender when anything is not pinned.
#
# Fails closed: a missing directory, a find error, no files found, or zero
# `uses:` references checked all exit non-zero.
#
# Flow-style mappings such as `- {uses: x@ref}` are refused rather than parsed;
# zizmor (unpinned-uses) and the repository's "require pinned actions" setting
# also back-stop them.
#
# Usage: .github/scripts/check-pinned-actions.sh [directory ...]
# Default directories: .github/workflows and .github/actions.
set -euo pipefail

dirs=("$@")
if [ "${#dirs[@]}" -eq 0 ]; then
  # .github/workflows must exist; .github/actions is optional.
  dirs=(.github/workflows)
  if [ -d .github/actions ]; then
    dirs+=(.github/actions)
  fi
fi

status=0
checked=0

files=()
for d in "${dirs[@]}"; do
  [ -d "$d" ] || { echo "::error::directory not found: ${d}"; exit 1; }
  while IFS= read -r -d '' f; do
    files+=("$f")
  done < <(find "$d" -type f \( -name '*.yml' -o -name '*.yaml' \) -print0)
done
if [ "${#files[@]}" -eq 0 ]; then
  echo "::error::no workflow or action files found in: ${dirs[*]}"
  exit 1
fi

flow_re='[{,][[:space:]]*["'"'"']?uses["'"'"']?[[:space:]]*:'
block_re='^[[:space:]]*(-[[:space:]]+)?["'"'"']?uses["'"'"']?[[:space:]]*:[[:space:]]*(.*)$'
digest_re='@sha256:[0-9a-f]{64}$'
sha_re='@([0-9a-f]{40}|[0-9a-f]{64})$'

for file in "${files[@]}"; do
  lineno=0
  while IFS= read -r line || [ -n "$line" ]; do
    lineno=$((lineno + 1))
    if [[ "$line" =~ $flow_re ]]; then
      echo "::error file=${file},line=${lineno}::flow-style uses: is not supported; write it as a block mapping"
      status=1
      continue
    fi
    if [[ "$line" =~ $block_re ]]; then
      ref="${BASH_REMATCH[2]}"
      ref="${ref%%#*}"                       # drop a trailing comment
      ref="${ref%"${ref##*[![:space:]]}"}"   # trim trailing spaces
      ref="${ref#[\"\']}"; ref="${ref%[\"\']}"
      checked=$((checked + 1))
      case "$ref" in
        ./*) continue ;;                     # local action or workflow
        docker://*)
          if [[ "$ref" =~ $digest_re ]]; then continue; fi
          echo "::error file=${file},line=${lineno}::unpinned image (needs @sha256 and 64 lowercase hex): ${ref}"
          status=1
          continue ;;
      esac
      if [[ "$ref" =~ $sha_re ]]; then
        continue
      fi
      echo "::error file=${file},line=${lineno}::not pinned to a full commit SHA: ${ref}"
      status=1
    fi
  done < "$file"
done

echo "Checked ${checked} uses: reference(s) in ${#files[@]} file(s)."
if [ "$checked" -eq 0 ]; then
  echo "::error::no uses: references were checked; refusing to pass"
  exit 1
fi
exit "$status"
