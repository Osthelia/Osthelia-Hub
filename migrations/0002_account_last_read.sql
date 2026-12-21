-- Osthelia-Hub — migrations/0002_account_last_read
--
-- @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
-- @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
-- @link      https://github.com/Osthelia/Osthelia-Hub

-- `last_polled_at` orders the reads, this one tells which accounts are overdue.
ALTER TABLE accounts ADD COLUMN last_read_at timestamptz;
