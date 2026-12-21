# Osthelia Hub

Shared external I/O for Osthelia apps: Discord notifications, X tweet watch, LLM classification, translation and, later,
live game data ingest. One Rust workspace, two binaries: `hub` (internal) and `ingest` (public).

## Run

```
cargo run -p hub
PORT=3001 cargo run -p ingest
```

`MODULES` chooses the modules of `hub` a process runs, all by default. Configuration comes from the environment, see [docs/configuration.md](docs/configuration.md) and the document of each
module below.

## Documentation

| Document | Content |
|---|---|
| [Architecture](docs/architecture.md) | Repository structure, crates, data flow |
| [Discord notifications](docs/modules/discord-notifications.md) | `POST /notify`: request, components, limits, errors |
| [Tweet watch](docs/modules/tweet-watch.md) | Daily watch of X accounts: rules, classification, webhooks |
| [HTTP contracts](docs/api.md) | Probes and module health |
| [Configuration](docs/configuration.md) | Environment variables |
| [Development](docs/development.md) | Toolchain, checks, tests, conventions |
| [Deployment](docs/deployment.md) | CI, image, staging and production |
| [PROJECT.md](PROJECT.md) | Goal, decisions and roadmap |

## Security

Report vulnerabilities privately, see [SECURITY.md](SECURITY.md).

## License

Osthelia Free License v2.0, see [LICENSE.md](LICENSE.md). Source file headers must be kept, and any deployment must
display "Based on Osthelia-Hub by Osthelia" as described in Appendix A of the license.
