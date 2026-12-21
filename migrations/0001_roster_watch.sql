-- Osthelia-Hub — migrations/0001_roster_watch
--
-- @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
-- @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
-- @link      https://github.com/Osthelia/Osthelia-Hub

CREATE TABLE accounts (
    -- Lowercase.
    handle text PRIMARY KEY,
    x_user_id text,
    last_seen_tweet_id bigint,
    last_polled_at timestamptz,
    fault_code text
);

CREATE TABLE subscriptions (
    app text NOT NULL,
    handle text NOT NULL REFERENCES accounts (handle),
    name text NOT NULL,
    PRIMARY KEY (app, handle)
);

CREATE INDEX subscriptions_handle ON subscriptions (handle);

CREATE TABLE signals (
    tweet_id bigint PRIMARY KEY,
    handle text NOT NULL REFERENCES accounts (handle),
    url text NOT NULL,
    body text NOT NULL,
    media jsonb NOT NULL,
    posted_at timestamptz NOT NULL,
    text_en text,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX signals_posted_at ON signals (posted_at);

-- One row per tweet and app: the result and its delivery to the app.
CREATE TABLE signal_apps (
    tweet_id bigint NOT NULL REFERENCES signals (tweet_id),
    app text NOT NULL,
    stage text NOT NULL CHECK (stage IN ('excluded', 'classified', 'error')),
    rule_id text,
    verdict text,
    topic text,
    players jsonb,
    reason text,
    model text,
    input_tokens bigint,
    output_tokens bigint,
    fault_origin text,
    fault_code text,
    revision integer NOT NULL DEFAULT 1,
    attempts integer NOT NULL DEFAULT 0,
    -- NULL once delivered or given up.
    next_attempt_at timestamptz DEFAULT now(),
    delivered_at timestamptz,
    PRIMARY KEY (tweet_id, app)
);

CREATE INDEX signal_apps_pending ON signal_apps (next_attempt_at) WHERE next_attempt_at IS NOT NULL;
CREATE INDEX signal_apps_errors ON signal_apps (tweet_id) WHERE stage = 'error';

-- The last pass, so a restart neither skips one nor runs it twice.
CREATE TABLE watch_state (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    last_pass_at timestamptz NOT NULL
);
