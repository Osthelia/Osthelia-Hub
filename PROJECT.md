# Osthelia Hub

Status (2026-12-21): phases 1 and 2 are written and pass their checks (`cargo fmt`, `clippy -D warnings` and `cargo
test` re-run on 2026-12-21 on Windows and in a Linux container, the database tests skipped without `TEST_DATABASE_URL`). The Hub side of
phases 3 and 4 (teams and players) is written and tested with fakes and a local PostgreSQL, never run against the real
services except one SocialData timeline read. Nothing is deployed, the current notifications worker still serves
production. The GC Stats side is written (branch `2.1.0`, not committed, with the `x_player_signals` migration).
The local git repository exists, files are staged, there is no commit yet and nothing is pushed.
It builds and passes its checks on Windows too (Ctrl+C and Ctrl+Break stand in for the Unix signals, development
only). Next: commit and push, run the CI, switch the image and deploy (section 9).

| Part | State |
|---|---|
| Workspace, `config`, `telemetry`, `http`, `domain` | Done |
| `providers/discord`, `features/notifications` | Done |
| `providers/x` | SocialData and fake, errors classified. Never called for real |
| `providers/llm` | Anthropic, OpenAI, Infomaniak and fake. Never called for real |
| `providers/translation` | DeepL and fake. Never called for real |
| `features/tweet-watch` | Paging, rules, classification, retries, one full pass. Wired into `hub` |
| `db`, `webhook` | Storage, delivery queue, signed calls to the apps |
| GC Stats endpoints (`docs/modules/tweet-watch.md`) | Written in `GC-Stats-Website`, never called by a running Hub |
| `ingest` | Empty shell, probes only (phase 5) |
| `errors`, `features/live-ingest` | Empty crates |
| CI, image publication and `Dockerfile` | Written, never run on GitHub (not pushed yet). The image was never built |

## 1. Goal

One Rust project for the external I/O shared by Osthelia apps (GC Stats, GC Scouting, and later others): Discord
notifications, X tweet watch, LLM classification, translation, and later the Overwolf live data ingest.

Reasons, in order:
1. **Fetch and classify once.** A player LFT tweet matters to both GC Stats and GC Scouting. Without a shared service, the
   X API and the LLM are paid twice and two prompts have to be maintained.
2. **Lower memory requests** on the cluster (see section 8). A bonus, not the main reason.

## 2. Boundary

| Osthelia Hub | Each app |
|---|---|
| X fetch, cursors, paging | Which accounts to follow (teams, players) |
| Prefilter rules, LLM call, translation | Admin review |
| Discord delivery | Roster edits, LFT status |
| Signal delivery to subscribed apps | Its own business database |

Rules:
- The Hub never reads or writes an app database.
- The Hub has its own database (accounts, cursors, raw signals, delivery queue).
- Results are pushed to apps through signed webhooks, with retries. Deliveries are idempotent (keyed by tweet id and app).
- The review state lives in the app, not in the Hub.

## 3. Binaries

One Cargo workspace, shared crates, two binaries:

| Binary | Exposure | Content |
|---|---|---|
| `hub` | Internal Service only, no Ingress | Discord notifications, tweet watch |
| `ingest` | Public | Overwolf live data receiver |

`ingest` is separate because it receives untrusted data from user machines, has a real time load with match peaks, and
must not hold the Discord token or the LLM keys. Its failure must not stop notifications.

Stack: Axum, Tokio, SQLx, PostgreSQL (same as RiotRelay).

## 4. Crate layout

The project is meant to grow into many features (notifications today, tweet watch, players and LFT, live ingest,
and others not yet named). The layout below is chosen so adding one is additive: a new crate, wired into `hub` or
`ingest`, nothing else touched.

```
Osthelia-Hub/
├── Cargo.toml                 workspace manifest
├── migrations/                SQLx migrations (Hub database only)
├── hub/                       binary: wires config, providers and features into the Axum app and the tweet watch job
├── ingest/                    binary: wires config and ingest only features into its own Axum app
└── crates/
    ├── domain/                 shared types and the tweet watch contracts (store, queue, app calls), no IO, no secrets
    ├── config/                 env loading and validation, one struct per binary
    ├── telemetry/               tracing init, JSON stdout layer
    ├── http/                   probes, request logs, graceful shutdown (hub and ingest)
    ├── errors/                 shared typed error kinds and context helpers
    ├── db/                     SQLx pool, tweet watch store and delivery queue, migrations runner (hub only)
    ├── webhook/                signed calls to the apps, sending of the queue with retries (hub only)
    ├── providers/
    │   ├── x/                   X fetch trait, SocialData impl, fake impl for tests
    │   ├── llm/                 tool call trait, Anthropic, OpenAI, Infomaniak and fake
    │   ├── translation/         translation trait, DeepL impl, fake impl
    │   └── discord/             Discord sender trait, impl, fake impl
    └── features/
        ├── notifications/       `POST /notify` and its validation (hub)
        ├── tweet-watch/        fetch, prefilter, classify, translate, store (hub)
        └── live-ingest/         Overwolf receiver (ingest, phase 5)
```

Rules:
- A crate under `features/` depends only on `domain`, `errors`, `config`, and the provider crates it needs. It never
  depends on another feature crate. A new capability is a new crate here, not a module added to an existing one.
  Tests may also use `http`, to mount a feature router the way the binary does.
- A crate under `providers/` exposes a trait plus a real implementation and a fake one, per the external services
  behind traits rule in `CLAUDE.md`. A new external service (another X source) is a new provider crate. The LLM providers share one
  crate, as they share the transport and the retries.
- `domain` carries no IO dependency (no `reqwest`, no `sqlx`, no Discord or LLM client), so `ingest` can depend on it
  without pulling in anything that could leak a secret.
- `db` and `webhook` hold the Hub's database access and its signing keys. `ingest`'s manifest never lists them as a
  dependency, so the Discord token and the LLM keys cannot reach it: not by discipline, by the dependency graph. CI
  checks this with `scripts/check-ingest-deps.sh` (based on `cargo tree -p ingest`) and fails if a forbidden crate
  shows up.
- A feature reaches the database and the apps through traits of `domain`, implemented by `db` and `webhook`, and wired
  by the binary.
- Decided (2026-12-20): a module that is down never stops the others. Each one has its own health route, apart from the
  probes of the binary.
- Decided (2026-12-20): a module can be restarted alone, behind `ADMIN_KEY`, without restarting the pod.
- Decided (2026-12-20): `MODULES` chooses the modules a `hub` process runs, so a module can be scaled or kept single
  apart from the others (one Deployment per group).
- `hub` and `ingest` stay thin: HTTP routing, job scheduling, wiring. No business logic in the binary crates.
- Naming: `providers/<name>` for an external integration, `features/<name>` for a business capability, a bare name
  under `crates/` for cross cutting infrastructure (`domain`, `config`, `telemetry`, `http`, `errors`, `db`, `webhook`).

## 5. Discord notifications (port of DiscordNotificationsWorker)

Implemented. The HTTP contract is the one of the worker, so callers change nothing but, at most, the Service URL. The reference is the
README of `../DiscordNotificationsWorker` and its `src/validate.ts`.

- `POST /notify`, `Authorization: Bearer <service key>`, body field `service` must match the key.
- Types: `message`, `embed`, `container`, with the same limits and error codes, plus the limits Discord applies to a
  whole message.
- Added by the Hub: `components` type and every display component (see `docs/modules/discord-notifications.md`). Nothing that needs Discord
  interactions.
- Statuses: 400 invalid JSON, 401 unauthorized, 422 validation or permanent Discord error, 429 rate limited (after 3 internal attempts,
  `retry_after` capped at 3 s).
- Probes: `/health`, `/api/healthz`, `/api/readyz`, and `/health/notifications` for the module.
- Configuration: `DISCORD_BOT_TOKEN`, `SERVICE_KEYS` (JSON map), `PORT` (default 3000).
- Graceful shutdown on `SIGTERM`, 20 s maximum.
- JSON logs on stdout.
- Limits added by the Hub: 1 MiB body (413), 10 s to receive it (408), 10 s per Discord call, 32 requests in flight.
- Stricter than the worker: `embed.timestamp` must be ISO 8601, and a malformed `SERVICE_KEYS` or a key shared by two
  services takes the module down. All differences are listed in `docs/modules/discord-notifications.md`.
- Contract test: 166 cases recorded from the worker (commit `64a9836`) by `scripts/generate-notify-fixtures.mjs`,
  replayed by `crates/features/notifications/tests/contract.rs`. Record them again if the worker changes before the
  switch.

## 6. Tweet watch

Written on both sides, never run against the real services. The former implementation (`apps/web/src/lib/roster-watch/`
and the `roster-watch` scheduled job of GC Stats) is removed from its `2.1.0` branch, its history is the reference. It
followed team accounts only.

**twitterapi.io shut down on 2026-12-19** (its API answers `410`). The former job cannot fetch anything anymore, so
there is nothing left to compare the phase 3 results with, beyond the tweets already stored.

**New source, decided (2026-12-19): SocialData** (socialdata.tools), billed $0.0002 per returned tweet, 120 requests per
minute. It is unofficial as the previous one, so keep the balance low and the trait in place. To check on real calls:
- The format of the media, its documentation does not describe it.
- Whether a shadow banned account returns its tweets on the timeline (it returned none on search).
- Whether the timeline `/twitter/user/{id}/tweets` holds retweets, and where a pinned tweet sits.
- Whether the text comes HTML escaped as on Twitter (`&amp;`, `&lt;`, `&gt;`). The Hub decodes these three, which
  only matters for a tweet holding them literally.

Decided (2026-12-21): the Hub reads the timeline `/twitter/user/{id}/tweets` (id resolved once and stored), no longer
`/twitter/search`. It has no date filter and about 20 tweets per page, so the window and the last seen id stop the paging
in code, and retweets it returns are billed then dropped.

Checked on a real call on 2026-12-21 (`ChainsSoul`, `cargo run -p x --example fetch`): the timeline answers (no `500`),
20 tweets per page with a next cursor, newest first, the pinned tweet (from 2023) first. Retweets are in it (most of the
page for that account, `retweeted_status` set, text starts with `RT @`), no reply. Photos, videos and their preview are
parsed. Still open: shadow banned accounts, and the HTML escaping of the text.

Seen on real calls on 2026-12-19: the search answered `500` (`Failed to fetch data from Twitter`) to every request,
53 in a row, so none of the points above is checked yet. The Hub reports it as `x_upstream_failed` and stops the pass
after 3 accounts in a row. They are read again at the next pass.

Behaviour to keep:
- The X source behind a provider trait, so it can be swapped. The date of a tweet now comes from its id, as the paging
  already does, not from `createdAt`.
- Paging until the last seen tweet id, 7 day window on a first run, 20 pages maximum per account.
- Retweets and replies skipped, pinned tweet does not stop paging.
- Rules before the LLM: other game first, then `never_exclude`, then the exclusion rules (now per app, see below).
- Classification with forced tool use (default model `claude-haiku-5-5`), verdict and topic invariants enforced in code.
- Images sent only when the visible text is short (under 80 characters). Retry without images on a 400.
- Run stopped after 3 consecutive tweets for which no app got an answer. Errored signals retried on a later run (50 at most per pass,
  posted in the last 7 days). Only the results that succeed are stored and delivered again.
- DeepL translation to English, only for tweets an admin will read. Optional, off without `DEEPL_API_KEY`.
- Every tweet is stored, excluded ones included, for audit.

Extensions:
- Player accounts (done 2026-12-21, see below), with LFT detection delivered to GC Stats and GC Scouting.
- Several subscriber apps per followed account. An account followed by two apps is fetched once.
- Polling tiers (active, LFT, inactive), because players far outnumber teams. The first tier is done: waves, below.

### Player accounts

Decided (2026-12-21). An app lists players in `x-accounts` with `"kind": "player"`. GC Stats lists the players that are
active, not ghost, have an X link on their profile and played a completed match (player or stand in, no forfeit) in
the last 90 days. The Hub:
- reads a team every pass, a player every 4 days, in waves of a quarter of the players per day (fixed hash of the
  handle, UTC day modulo 4), and a player not read for 5 days at the next pass;
- judges a player with its own config, `rules/gc-stats-players.toml`: looking for a team (`lft`), looking for players
  (`lfp`), joining or leaving a team (`roster_join`, `roster_leave`);
- keeps teams and players apart as two channels (`gc_stats`, `gc_stats_players`) in `subscriptions` and `signal_apps`,
  both delivered to the endpoints of the app, so no migration was needed. The signal carries `"kind": "player"`.

GC Stats stores them in `x_player_signals` (no admin review yet). The list is meant for GC Scouting later. Not tried on
real accounts: the prompt and the prefilter of the players are a first version, to tune on reviewed tweets.

### LLM providers

Decided (2026-12-19): Anthropic (default, `claude-haiku-5-5`), OpenAI (`gpt-6-luna`) or Infomaniak AI Services (no
default model), chosen by `LLM_PROVIDER`. One provider at a time, no fallback from one to another. To check on real calls:
- Infomaniak: its documentation does not settle the forced tool call, the image parts and `reasoning_effort`.
- A larger Claude model can refuse the forced tool call, a larger GPT model can require another route.
- The prompt is tuned on Claude, the other providers need the phase 3 comparison too.

### Failures and who they belong to

Decided (2026-12-19). Every failure told to an app carries `{ "origin", "code" }` (`domain::Fault`), the code is stable.

| Origin | Meaning | Hub log level | App error tracker |
|---|---|---|---|
| `hub` | Our code, configuration, credentials or quota | `error` | Nothing, the Hub reports it |
| `provider` | The third party failed | `warn` | Nothing |
| `account` | The followed account cannot be read | `warn` | Nothing, shown to an admin |

`hub` and `ingest` send their `error` logs and panics to Rustrak through the Sentry SDK (`SENTRY_DSN`, one project per
binary), grouped by message and `code`. Not tried against the real Rustrak yet.

The daily pass of the tweet watch is reported to a cron monitor. The notifications raise critical alerts on unusual
activity, with thresholds read from an uncommitted file (`ALERTS_FILE`, `docs/configuration.md`).

An app only reports to Rustrak its own failures, such as a webhook it cannot process. The watch logs a failure once per
pass with the number of times it happened, not once per account. Apps receive the faults of their accounts with the
account statuses, and the failed classifications with the signals. Faults of the Hub are left out of the account
statuses.

### Rules per subscriber app

Decided (2026-12-19). Each subscriber app (GC Stats, GC Scouting, later others) has one config file, `crates/features/tweet-watch/rules/<app>.toml`,
holding its block of the LLM prompt, its topics and its prefilter rules. `crates/features/tweet-watch/rules/base.md` holds the generic part of the
prompt and nothing about a game, a team or an app.

For one tweet:
1. Take the configs of the apps subscribed to the account.
2. Run the prefilter of each config on its own. A tweet useless to one app may matter to another.
3. Compose the system prompt: the base, then the block of each config still interested, ordered by id so the prompt
   cache is stable. No config left means no LLM call.
4. Make one call. The tool schema has one object per config (`verdict`, `topic`, `players`, `reason`), so the answers do
   not mix. An invalid answer for one app does not discard the others.
5. Enforce the verdict and topic invariants in code, from the topic lists of the config.

Verdicts are generic: `relevant`, `not_relevant`, `unsure` (the former job says `roster` and `not_roster`, GC Stats maps
them when it receives a signal). A topic belongs to exactly one list, which decides the verdict: a `relevant` topic forces
`relevant`, an `unsure` topic forces `unsure`, and a `relevant` verdict on a `not_relevant` topic becomes `unsure`.

Files are embedded in the binary and validated by the tests, and at startup when the watch is on. Changing a rule
means a new build. A new app is a new file and one line in `catalog.rs`.

The GC Stats rules are checked against `rules.ts` on cases recorded by `scripts/generate-rules-fixtures.mjs`. The
backreference of `hype_stretch` became `min_repeated_letters`, to stay on the linear time `regex` crate.

Limits to watch:
- Blocks share one prompt, so editing one app's block can change another app's results. Replay reviewed tweets after a
  change. If blocks interfere too much, make one call per config, the file format stays the same.
- The composed prompt differs from the current one, even with GC Stats alone, so the phase 3 comparison is needed.

### Followed accounts and delivery

Decided (2026-12-19): the Hub reads the accounts from each app at the start of every pass, the app stays their only
source. An app that cannot be read keeps the accounts of the last pass. The endpoints and the signature are in
`docs/modules/tweet-watch.md`.

- A pass runs daily (`TWEET_WATCH_HOUR`, default 06:00 UTC), or at startup when one was missed. It is recorded once
  the accounts are read: a pass that cannot read them is tried again 10 minutes later, a pass that crashes the process
  waits for the next day, and a pass stopped by a shutdown is run again by the next process (accounts already read keep
  their cursor).
- A database lock keeps replicas from running it twice.
- Every stored tweet is delivered, excluded ones included, so an admin can report a missed one.
- Deliveries are sent every minute. A failed one is retried with backoff, 20 attempts (about three days), then given up.
  Once an app is down, its other deliveries of the batch wait a minute without spending an attempt. A delivery the app
  refuses (4xx) does not hold back the others.
- An app removed from `WATCH_APPS` loses its subscriptions and its pending deliveries at the next pass.
- A tweet is delivered again when a failed classification succeeds later.
- An X failure that would hit every account (credentials, credit, rate limit, shutdown) stops the pass.

## 7. Live data ingest (later)

Decided (2026-12-17): the ValorantApp server becomes the `ingest` binary of this project, and ValorantApp is reworked
from scratch.

`../ValorantApp/server` and `../ValorantApp/PROJECT.md` are a reference only (GEP knowledge, `POST /v1/ingest`,
`GET /v1/widgets/live`, limits found so far). The contract between the new app, `ingest` and its consumers (GC Stats,
Playora, `osthelia-widgets`) is to be redesigned.

## 8. Memory

Production `requests`. Only the first line is read from the manifests (`../migration-infomaniak`), the rest are
estimates (96 Mi per new Node service, 32 Mi per Rust service).

| Scenario | Requests |
|---|---|
| Today: notifications worker (roster watch runs inside `gc-stats-web-cron`) | 48 Mi |
| 3 separate Node services | about 240 Mi |
| 3 separate Rust services | about 96 Mi |
| Rust, `hub` and `ingest` | about 64 Mi |

Moving the tweet watch out does not shrink `gc-stats-web-cron` (320 Mi), which still runs the other jobs.

Measured on 2026-12-19: the release build of `hub` uses about 4.4 MiB (RSS) at idle with the
tweet watch off, and about 10 MiB with it on and no account to read. Not measured under load.

## 9. Operations

- `hub` can run with several replicas (the current notifications worker has an HPA, up to 3 in production). The tweet
  watch runs in a single replica, split from the others with `MODULES`, and a database lock guards against two.
- Production and staging overlays live in `../migration-infomaniak/gitops`.
- The tweet watch needs its own PostgreSQL database, and stays off until `WATCH_APPS` is set.
- Secrets: Discord token, service keys, database URL, SocialData key, LLM key (Anthropic, OpenAI or Infomaniak), DeepL key, webhook signing keys, Rustrak DSN
  (optional).

Remaining steps to switch notifications from the worker to the Hub:
1. Commit and push the repository, then run the CI, including the image build and scan.
2. Declare `ghcr.io/osthelia/osthelia-hub` in the GitOps repository, then enable the tag bump (`docs/deployment.md`).
3. Check the production `SERVICE_KEYS` against the rules of section 5.
4. Test on staging with the real bot token. No real Discord message has been sent by the Hub so far.
5. Switch production, then retire the worker.

Remaining steps to get the tweet watch back:
1. Provide a PostgreSQL database for the Hub and the secrets. The `WATCH_APPS` URL of GC Stats is
   `http://<service>/api/internal/hub`, its secret is `OSTHELIA_HUB_WEBHOOK_SECRET` on the GC Stats side.
2. Check SocialData, the LLM and DeepL on real calls (section 6).
3. Release GC Stats 2.1.0 and remove its `0 6 * * *` CronJob in GitOps.
4. Test on staging, then enable it in production.

No tweet watch runs in production until then.

## 10. Phases

1. **Technical foundation** (done). Workspace and the crate layout from section 4: empty `hub` and `ingest` shells that
   start, log, and answer their health probes, plus CI (`cargo fmt --check`, `cargo clippy --all-targets -- -D
   warnings`, `cargo test`). No business logic yet.
2. **Notifications.** Port with contract tests against the current worker (done), then switch the image (to do).
3. **Team tweet watch.** Hub side and GC Stats side (done). Compare the results with the tweets already stored by the
   former job, no replay tool exists yet.
4. **Players and LFT.** Hub side and GC Stats side written (player accounts, waves, `gc_stats_players` config, delivery).
   Left: GC Scouting as a subscriber, an LFT tier (more frequent reads of players looking for a team), tuning of the
   player prompt and prefilter on reviewed tweets, and the cost estimate (section 11).
5. **Ingest.** With the ValorantApp rework.

## 11. Open questions

- Player identity: do GC Stats and GC Scouting share an identifier? The X user id could be the matching key.
- Where classifier examples go (per config most likely), none exist yet.
- Cost of player polling on SocialData and on the LLM, to estimate before phase 4.
</content>
</invoke>
