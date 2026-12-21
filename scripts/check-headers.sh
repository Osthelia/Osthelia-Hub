#!/usr/bin/env bash
# Osthelia-Hub — scripts/check-headers
#
# @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
# @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
# @link      https://github.com/Osthelia/Osthelia-Hub

# Every source file starts with the file header. `crates/features/tweet-watch/rules/` is left out: its content is sent to the LLM.
set -euo pipefail
cd "$(dirname "$0")/.."

status=0
while IFS= read -r file; do
  head=$(head -n 8 "$file")
  for tag in 'Osthelia-Hub — ' '@copyright' '@license' '@link'; do
    if ! grep -qF -- "$tag" <<<"$head"; then
      echo "missing file header: $file" >&2
      status=1
      break
    fi
  done
done < <(find . \( -name target -o -name .git \) -prune -o -type f \
  \( -name '*.rs' -o -name '*.mjs' -o -name '*.sh' -o -name '*.sql' -o -name Dockerfile \) -print)

if [[ $status -eq 0 ]]; then echo "file headers are present"; fi
exit $status
