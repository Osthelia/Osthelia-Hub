# Configuration

Everything comes from the environment. An example is in [.env.example](../.env.example), the file is not loaded
automatically. Rejected values are never logged. An invalid value of the variables below stops the startup, an invalid
value of a module only takes that module down.

## Both binaries

| Variable | Default | Content |
|---|---|---|
| `PORT` | `3000` | Listen port |
| `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug` or `trace` |
| `SENTRY_DSN` | none | Rustrak project receiving the errors (Sentry protocol). Nothing is sent while empty |
| `SENTRY_ENVIRONMENT` | `production` | Environment shown on each error |

Only `error` logs and panics are sent: failures of a provider or of a followed account are `warn` logs and stay out.
A configuration error found before the SDK starts (port, log level, modules, admin key) is only logged.

## `hub`

| Variable | Default | Content |
|---|---|---|
| `MODULES` | all | Modules this process runs, comma separated: `notifications`, `tweet-watch`. An unknown name is refused |
| `ADMIN_KEY` | none | Key of the [module restarts](api.md#module-restart), 32 characters or more. They are off while empty |

## Modules

The variables of a module are in its own document:

- [Discord notifications](modules/discord-notifications.md#configuration)
- [Tweet watch](modules/tweet-watch.md#enabling-it)
