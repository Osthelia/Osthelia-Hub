#!/usr/bin/env bash
# Osthelia-Hub — scripts/check-ingest-deps
#
# @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
# @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
# @link      https://github.com/Osthelia/Osthelia-Hub

# `ingest` is public: it must not be able to reach the Discord token, the LLM keys or the Hub database.
set -euo pipefail

forbidden='db|webhook|x|llm|translation|discord|notifications|tweet-watch|sqlx'

tree=$(cargo tree --locked -p ingest -e normal,build --prefix none --all-features)
if found=$(grep -E "^(${forbidden}) v" <<<"$tree"); then
  echo "ingest depends on forbidden crates:" >&2
  sort -u <<<"$found" >&2
  exit 1
fi
echo "ingest dependencies are clean"
