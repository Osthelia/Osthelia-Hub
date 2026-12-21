# Architecture

## Binaries

| Binary | Exposure | Content | Secrets |
|---|---|---|---|
| `hub` | Internal Service, no Ingress | Discord notifications, tweet watch | Discord token, service keys, database, third party keys, webhook secrets |
| `ingest` | Public | Live data receiver (probes only so far) | None |

## Repository

```
Osthelia-Hub/
├── hub/                    internal binary: wiring and scheduling
├── ingest/                 public binary: wiring
├── crates/
│   ├── domain/             shared types and traits of the tweet watch, no IO, no secrets
│   ├── config/             environment loading and validation, one struct per binary
│   ├── telemetry/          JSON logs on stdout, errors to Rustrak
│   ├── http/               probes, request logs, graceful shutdown
│   ├── errors/             shared error kinds (empty so far)
│   ├── db/                 PostgreSQL pool, migrations, tweet watch store and delivery queue
│   ├── webhook/            signed calls to the apps, sending of the queue
│   ├── providers/
│   │   ├── discord/        Discord sender: REST and fake
│   │   ├── x/              X source: SocialData and fake
│   │   ├── llm/            forced tool call: Anthropic, OpenAI, Infomaniak and fake
│   │   └── translation/    translator: DeepL and fake
│   └── features/
│       ├── notifications/  POST /notify and its validation
│       ├── tweet-watch/   fetch, prefilter, classify, translate, store (rules/: base prompt and one config per app)
│       └── live-ingest/    live data receiver (empty so far)
├── migrations/             SQL migrations of the Hub database
├── scripts/                CI checks and fixture generators
├── docs/                   technical documentation
├── .github/                CI workflow and Dependabot
├── Dockerfile              image of `hub`
└── deny.toml               dependency policy
```

## Dependency rules

```
hub, ingest ──> features ──> providers ──> domain
     │              │                        ▲
     └──> http, config, telemetry            │
     └──> db, webhook (hub only) ────────────┘
```

* A feature never depends on another feature. A new capability is a new crate under `features/`.
* A provider exposes a trait, a real implementation and a fake one.
* A feature reaches the database and the apps through traits of `domain`, implemented by `db` and `webhook`, wired by the
  binary.
* `domain` has no IO dependency.
* `ingest` must not depend on `db`, `webhook`, `sqlx`, the providers or the `hub` features.
  `scripts/check-ingest-deps.sh` fails the CI otherwise.
* The binaries hold no business logic.

## Modules

A module that cannot start, or stops working, is reported by its [health route](api.md#module-health) and never stops
the others. It can be [restarted](api.md#module-restart) alone. Only the shared settings, the listen port and the signal handlers can stop a binary.

Each module documents its flow, configuration, health and data in its own file:

- [Discord notifications](modules/discord-notifications.md)
- [Tweet watch](modules/tweet-watch.md)

## Database

Schema in `migrations/`. An applied migration is never edited: add a new file.
