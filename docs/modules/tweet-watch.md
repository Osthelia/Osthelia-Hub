# Tweet watch

Once a day, `hub` reads the X accounts each app follows, classifies their new tweets with an LLM and sends the results
to the apps (`crates/features/tweet-watch`).

```
apps ──followed accounts──▶ hub ──▶ X (SocialData) ──▶ rules ──▶ LLM ──▶ database ──webhook──▶ apps
```

> **State (2026-12-20):** written, never run successfully against the real services, not in production. On 2026-12-19
> every SocialData search answered `500`. The Hub now reads the timeline instead (2026-12-21), not yet tried for real. See [PROJECT.md](../../PROJECT.md).

## Contents

- [Enabling it](#enabling-it)
- [The daily pass](#the-daily-pass)
- [Rules of an app](#rules-of-an-app)
- [Classification](#classification)
- [App endpoints](#app-endpoints) and [delivery](#delivery)
- [Failures](#failures) and [health](#health)
- [Database](#database)
- [Code and tests](#code)

## Enabling it

The watch is off while `WATCH_APPS` is empty.

| Variable | Required | Content |
|---|---|---|
| `WATCH_APPS` | yes | `{"gc_stats":{"url":"http://app/api/hub","secret":"<32 characters or more>"}}` |
| `DATABASE_URL` | yes | PostgreSQL database of the Hub |
| `SOCIALDATA_API_KEY` | yes | X source |
| `LLM_PROVIDER` | no | `anthropic` (default), `openai` or `infomaniak` |
| `LLM_MODEL` | for `infomaniak` | Default `claude-haiku-5-5` (Anthropic) or `gpt-6-luna` (OpenAI) |
| `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `INFOMANIAK_API_KEY` | chosen provider | Only one is read |
| `INFOMANIAK_PRODUCT_ID` | for `infomaniak` | AI Services product |
| `DEEPL_API_KEY` | no | No translation without it |
| `TWEET_WATCH_HOUR` | no | Hour of the daily pass, UTC (default `6`) |

The other variables are only read once `WATCH_APPS` is set. Each id of `WATCH_APPS` must have a rules file. An invalid
setting or a database outage takes this module down, the rest of `hub` runs. Migrations are applied when the watch
starts.

Run it in one replica (`tweet-watch` in the `MODULES` of a single Deployment). Should two run it anyway, during a
rollout for example, the database lock still lets only one work.

## The daily pass

`hub` wakes every minute. A database lock lets only one replica work.

1. **Accounts.** Read the followed accounts of each app. An app that cannot be read keeps those of the last pass. An app
   removed from `WATCH_APPS` loses its subscriptions and pending deliveries.
2. **Collect.** For each account, fetch the tweets posted since the last one seen (7 days on a first run, 20 pages at
   most). Retweets and replies are skipped. An account followed by several apps is fetched once.
3. **Filter.** Run the [rules](#rules-of-an-app) of each app following the account.
4. **Classify.** One LLM call per tweet, for the apps still interested.
5. **Translate.** To English, only when a verdict is `relevant` or `unsure`.
6. **Store.** Every tweet is stored with one result per app, excluded ones included, and queued for delivery.
7. **Retry.** Failed classifications of the last 7 days, 50 at most.
8. **Statuses.** Tell each app how reading its accounts went.

### Scheduling

- A pass missed while the Hub was down runs at startup.
- A pass that cannot read the accounts from the database is tried again 10 minutes later.
- A pass is recorded once the accounts are known, so one that crashes the process waits for the next day.
- A pass stopped by a shutdown is run again by the next process, accounts already read keep their position.
- The queue is sent after the pass, so nothing is delivered while a pass runs.

### When a pass stops early

- X refuses the credentials, has no credit left, still rate limits or has shut down.
- X fails (server error, timeout, unreachable or cannot read X) for 3 accounts in a row.
- The LLM answers no app for 3 tweets in a row. While retrying, a tweet the model refuses, truncates or answers badly
  does not count, so it cannot hold back the other retries.

## Players

An app can list player accounts next to its teams, with `"kind": "player"`. Players are far more numerous and post
less about what matters, so:

- **Waves.** A team is read every pass. A player is read once every 4 days: the players are split in 4 groups by a
  fixed hash of the handle, and the pass of a day reads one group (UTC day number modulo 4). A player not
  successfully read for 5 days (Hub down on its day, failed reads), or whose every read failed, is read at each pass
  until one succeeds. An account followed as a team by any app is read every day.
- **Rules.** A player has its own config, `rules/<app>_players.toml` (id `<app>_players`), optional. It judges whether the
  tweet is a player looking for a team (`lft`), a recruiter looking for players (`lfp`), or a join or leave of a team
  (`roster_join`, `roster_leave`). In the code the id of the app and the id of its players are two channels: the
  subscriptions, the results and the deliveries of the players are kept apart from those of the teams, and reach the same
  endpoints of the app. An app id of `WATCH_APPS` cannot end with `_players`.
- **Cost.** A player read costs one page (about 20 tweets) like a team, but 4 times less often.

## Rules of an app

Each app has one file, `rules/<app>.toml`, and `rules/base.md` is the part of the prompt they share. Both live in
`crates/features/tweet-watch/rules/`. The files are embedded in the binary: **changing a rule means a new build**.

For one tweet, in this order:

1. `other_games` keywords exclude it (rule id `other_game`).
2. `never_exclude` keywords send it to the LLM.
3. The first matching `[[exclude]]` rule excludes it.
4. Otherwise it goes to the LLM.

Keywords match whole words and ignore case, except `case_sensitive_keywords`.

```toml
id = "gc_stats"              # a to z, 0 to 9 and _, used in WATCH_APPS

[llm]
prompt = """..."""           # block of the system prompt for this app

[llm.topics]                 # a topic belongs to one list, which drives the verdict
relevant = ["roster_join"]   # at least one
unsure = ["tryouts"]
not_relevant = ["noise"]     # at least one

[other_games]
any_keywords = ["overwatch"]
case_sensitive_keywords = ["LoL"]

[never_exclude]
any_keywords = ["welcome"]

[[exclude]]
id = "highlight"
any_keywords = ["clutch"]
requires_media = "video"
```

| Field of `[[exclude]]` | Meaning |
|---|---|
| `any_keywords`, `regex`, `min_repeated_letters` | The rule matches when one of them does |
| `requires_media` | Also requires a `photo` or a `video` |
| `max_words` | Also requires at most this many words. Alone, it is the whole condition |

The rules of `gc_stats` are `highlight`, `matchday`, `stream`, `giveaway`, `sponsor`, `result`, `gg`, `birthday`,
`hype_stretch` and `short_reaction`.

### Adding an app

1. Write `crates/features/tweet-watch/rules/<app>.toml`.
2. Add it to `APPS` in `crates/features/tweet-watch/src/catalog.rs`.
3. Add its entry to `WATCH_APPS` and build.

The apps share one prompt, so a change to one block can change the results of another: check reviewed tweets again.

## Classification

The system prompt is `base.md` followed by the block of each interested app. The model is forced to call one tool, with
one object per app.

| Field | Value |
|---|---|
| `verdict` | `relevant`, `not_relevant` or `unsure` |
| `topic` | One of the topics of the app |
| `players` | 20 at most |
| `reason` | 500 characters at most |

The code does not trust the answer:

- A `relevant` topic forces `relevant`, an `unsure` topic forces `unsure`.
- `relevant` on a `not_relevant` topic becomes `unsure`.
- A missing or invalid answer for one app does not discard the others.

Images (4 at most, the preview for a video) are sent only when the visible text is under 80 characters. If the request
is refused with them, it is made again without.

## App endpoints

An app exposes three endpoints under its `url`. Any 2xx status is a success, redirects are not followed, each call times
out after 10 s.

| Endpoint | Body | Expected answer |
|---|---|---|
| `GET x-accounts` | none | The full list of followed accounts |
| `POST x-account-status` | `{"accounts":[{"handle","user_id","fault"}]}` | Ignored |
| `POST x-signals` | One tweet and its result | Ignored |

### `GET x-accounts`

```json
{ "accounts": [{ "handle": "team", "name": "Team name" }, { "handle": "ana", "name": "Ana", "kind": "player" }] }
```

`kind` is `team` (default, so an app that only follows teams sends none) or `player`, see [players](#players). 5000 accounts and 1 MiB at most. Handles are lowercased. An invalid account is skipped, but a list with no readable account is refused. Names are cut to 100 characters and
given to the LLM. A failed read is tried 3 times.

### `POST x-signals`

```json
{
  "tweet": {
    "id": "1", "url": "https://x.com/team/status/1", "handle": "team", "text": "", "text_en": null,
    "media": [{ "kind": "photo", "url": "https://", "preview_url": null }], "posted_at_ms": 0
  },
  "result": {
    "stage": "classified", "verdict": "relevant", "topic": "roster_join", "players": [], "reason": "",
    "model": "claude-haiku-5-5", "input_tokens": 0, "output_tokens": 0
  }
}
```

The other results are `{"stage":"excluded","rule_id":""}` and `{"stage":"error","fault":{"origin","code"}}`. Token
counts are those of the whole call, shared by the apps it answered.

A signal of a player has `"kind": "player"` at the top level (absent or `"team"` for a team), and its own topics, see
[players](#players).

**The app must upsert by `tweet.id`**: the same tweet is sent again when a failed classification succeeds later, or
after an interrupted delivery.

### Signature

Every call carries:

| Header | Value |
|---|---|
| `x-osthelia-timestamp` | Unix seconds |
| `x-osthelia-signature` | `v1=` then the hex HMAC SHA-256, keyed by the app secret |

The signed text is `<timestamp>\n<METHOD>\n<path>\n<body>`. The app must compare in constant time and refuse a
timestamp older than 5 minutes.

## Delivery

- The queue is read every minute.
- A failed delivery is retried after 1 minute, then twice as long each time, 6 hours at most.
- It is given up after 20 attempts, about three days.
- When an app is down, its other deliveries of the batch wait a minute without using an attempt.
- A delivery refused with a 4xx (other than 408 and 429) does not hold back the others.
- A result that cannot be read from the database is logged and looked at again 6 hours later.

## Failures

A failure told to an app is `{"origin","code"}`. The codes are stable.

| Origin | Meaning | Log level |
|---|---|---|
| `hub` | Our code, configuration, credentials or quota | `error` |
| `provider` | A third party failed | `warn` |
| `account` | The followed account cannot be read | `warn` |

| Source | Codes |
|---|---|
| X, `hub` | `x_unauthorized`, `x_no_credits`, `x_rate_limited`, `x_request_rejected` |
| X, `provider` | `x_unavailable`, `x_upstream_failed`, `x_failed`, `x_timeout`, `x_unreachable`, `x_invalid_response`, `x_discontinued` |
| X, `account` | `x_unknown_account`, `x_page_limit` (older tweets skipped) |
| LLM, `hub` | `llm_unauthorized`, `llm_no_credits`, `llm_rate_limited`, `llm_request_rejected` |
| LLM, `provider` | `llm_unavailable`, `llm_timeout`, `llm_unreachable`, `llm_invalid_response`, `llm_invalid_answer`, `llm_no_tool_call`, `llm_truncated`, `llm_refused` |
| Translation (logs only) | `translation_*`, the original text is kept |
| Hub | `db_failed` |

An account X no longer finds (deleted or suspended) is `x_unknown_account`: its stored id is forgotten and the handle
is resolved again at the next read.

Faults of `hub` origin are left out of the account statuses. With `SENTRY_DSN`, errors go to Rustrak and each pass is
reported to the cron monitor `osthelia-hub-tweet-watch`, created by its first check-in: a pass that fails, stops early,
lasts over 60 minutes or does not start within 15 minutes of its hour opens an issue.

| Provider | Timeout per call | Attempts |
|---|---|---|
| SocialData | 20 s | 4 |
| LLM | 30 s | 4 |
| DeepL | 15 s | 3 |

## Health

`GET /health/tweet-watch`, see [the format](../api.md#module-health). `off` while `WATCH_APPS` is empty.

| Code | Cause | Back up |
|---|---|---|
| `invalid_config` | Missing or invalid variable | After a [restart](../api.md#module-restart) or a new pod with a valid one |
| `setup_failed` | An app without a rules file, or a client that could not be built | After a restart of the module |
| `starting` | The database is not migrated yet | Once it is |
| `db_failed` | The database cannot be migrated or used | At the next minute it answers |
| `pass_failed` | The last pass failed or [stopped early](#when-a-pass-stops-early) | After a pass that succeeds |
| `stopped` | The job crashed (panic), no pass runs anymore | After a restart of the module |

The state is kept in memory by each replica: `pass_failed` is only known to the one that ran the pass, and is forgotten
on a restart. An app that cannot be reached does not take the module down, its deliveries are retried.

A [restart](../api.md#module-restart) stops the job, waiting 5 s at most, then starts a new one. A pass in progress is
interrupted and run again, accounts already read keep their position. The state is `starting` until the database answers.

## Database

Schema in `migrations/`.

| Table | Content |
|---|---|
| `accounts` | Followed handles, X user id, last tweet seen, last try, last successful read, last fault |
| `subscriptions` | Which channel follows which account |
| `signals` | Stored tweets |
| `signal_apps` | Result per tweet and channel (app, or app followed by `_players`), and its delivery state |
| `watch_state` | Date of the last pass |

## Code

| Path | Role |
|---|---|
| `hub/src/watch.rs` | Wiring and scheduling |
| `crates/features/tweet-watch` | Pass, collection, rules, prompt, answers |
| `crates/providers/x` | X source |
| `crates/providers/llm` | LLM providers |
| `crates/providers/translation` | DeepL |
| `crates/db` | Store and delivery queue |
| `crates/webhook` | Signed calls to the apps |
| `crates/features/tweet-watch/rules/` | Prompt and rules |

The design and the decisions behind it are in section 6 of [PROJECT.md](../../PROJECT.md).

The `gc_stats` rules are replayed against cases recorded by `scripts/generate-rules-fixtures.mjs`. To read a real account
from X (billed): `SOCIALDATA_API_KEY=... cargo run -p x --example fetch -- <handle>`.

`cargo test -p tweet-watch` runs on fakes. The tests of `db` need PostgreSQL through `TEST_DATABASE_URL`, see
[development](../development.md).
