# Discord notifications

The apps ask `hub` to send Discord direct messages with one call: `POST /notify`. It replaces
`DiscordNotificationsWorker` and keeps its contract.

```
app  ──POST /notify──▶  hub (validation)  ──REST──▶  Discord  ──▶  user
```

- The calling app writes and translates the text. The Hub has none of its own.
- Everything is checked before Discord is called.
- Only display content: nothing that makes Discord call an app back.

## Contents

- [Quick start](#quick-start)
- [Request](#request) and message types
- [Blocks](#blocks), [controls](#controls) and [message limits](#limits-on-a-whole-message)
- [Response and errors](#response)
- [Configuration](#configuration) and [activity alerts](#activity-alerts)
- [Health](#health)
- [Differences with the worker](#differences-with-the-worker)
- [Code and tests](#code)

## Quick start

```bash
curl -X POST http://localhost:3000/notify \
  -H "Authorization: Bearer $SERVICE_KEY" \
  -H "Content-Type: application/json" \
  -d '{"discordId":"123456789012345678","service":"gc-stats","message":"Match starts in 10 minutes"}'
```

| Need | `type` |
|---|---|
| A sentence, a few images, one link | [`message`](#message) |
| A card with a title and fields | [`embed`](#embed) |
| A laid out block with a colored edge | [`container`](#container) |
| Free layout, several containers | [`components`](#components) |

## Request

```http
POST /notify
Authorization: Bearer <service key>
Content-Type: application/json
```

| Field | Required | Value |
|---|---|---|
| `discordId` | yes | Recipient, 17 to 20 digits |
| `service` | yes | Name of the service the key belongs to |
| `type` | no | `message` (default), `embed`, `container` or `components` |

The other fields depend on `type`.

### `message`

| Field | Required | Value |
|---|---|---|
| `message` | yes | 1900 characters at most |
| `images` | no | 4 HTTPS URLs at most |
| `button` | no | One [link button](#controls) |

### `embed`

| Field | Required | Value |
|---|---|---|
| `embed` | yes | See below |
| `button` | no | One [link button](#controls) |

All embed fields are optional, but something must be left to show.

| Field | Value |
|---|---|
| `title` | 256 characters at most |
| `description` | 4096 characters at most |
| `url` | HTTPS |
| `color` | Integer, `0` to `16777215` |
| `timestamp` | ISO 8601 |
| `authorName` | 256 characters at most |
| `authorUrl`, `authorIconUrl` | HTTPS, ignored without `authorName` |
| `thumbnailUrl`, `imageUrl` | HTTPS |
| `footerText` | 2048 characters at most |
| `footerIconUrl` | HTTPS, ignored without `footerText` |
| `fields` | 25 at most: `name` (256), `value` (1024), `inline`? |

The title, description, author name, footer text, field names and field values are limited to 6000 characters in total.

### `container`

```json
{
  "discordId": "123456789012345678",
  "service": "gc-stats",
  "type": "container",
  "container": {
    "accentColor": 5793266,
    "blocks": [
      { "kind": "text", "content": "## Match result" },
      { "kind": "separator" },
      { "kind": "buttons", "buttons": [{ "label": "Details", "url": "https://example.com/match/1" }] }
    ]
  }
}
```

`container` takes `blocks` (1 to 20), `accentColor` and `spoiler`.

### `components`

`blocks` (1 to 40) sits at the root of the body, without a surrounding container. A block may also be
`{"kind":"container", ...}` with the fields of `container`, which allows several containers in one message.

## Blocks

A `?` marks an optional field.

| `kind` | Fields |
|---|---|
| `text` | `content` (Markdown) |
| `images` | `urls`, or `items`: `{"url","description"?,"spoiler"?}`, 1 to 10 |
| `separator` | `large`?, `divider`? |
| `buttons` | `buttons`: 1 to 5 [controls](#controls) |
| `section` | `texts`: 1 to 3 strings, `accessory`: a control or a thumbnail |
| `file` | `name`, `data` (base64), `spoiler`? |
| `collapsible` | `items`: 1 to 10 of `{"label","description"?,"expanded"?,"blocks"}` |

Image descriptions are limited to 1024 characters, collapsible labels and descriptions to 100. A collapsible item
cannot hold a container or another collapsible.

### Thumbnail

```json
{ "thumbnail": { "url": "https://example.com/logo.png", "description": "Team logo", "size": "small" } }
```

`size` is `large-responsive` (default), `large`, `medium-responsive`, `medium` or `small`. `spoiler` is also accepted.

### File

The file travels inside the JSON body, so the Hub never downloads a URL given by a caller.

- `name` takes `A-Z a-z 0-9 . _ -`, up to 100 characters, not starting with a dot, unique in the message.
- A message holds 10 files at most.
- The 1 MiB body limit keeps them under about 750 KiB in all.

## Controls

| Control | Shape |
|---|---|
| Link button | `{"label","url","emoji"?,"disabled"?}` |
| Premium button | `{"skuId"}` |
| Overflow menu | `{"menu":[{"label"?,"items":[{"label","url","description"?,"emoji"?,"disabled"?}]}]}` |

- Button and menu item labels are limited to 80 characters. A button label is optional next to an `emoji`.
- Button and menu item URLs are HTTPS, 512 characters at most.
- A menu holds 8 items at most across all its groups, with descriptions of 100 characters at most.
- `emoji` is a Unicode emoji as a string, or `{"id","name","animated"?}` for a custom one.

Action buttons, select menus and modals are not offered: they need the application to receive Discord interactions.

## Limits on a whole message

For `container` and `components`:

- 4000 characters across all `text` blocks and section texts.
- 40 components. Each block counts as one, as do each section text, section accessory, button, menu and menu item,
  including inside containers and collapsibles. Collapsible items and menu groups do not count.

## Response

```json
{ "ok": true, "channelId": "111", "messageId": "222" }
```

A failure answers `{"ok":false,"error":"<code>"}`.

| Status | Codes | Meaning |
|---|---|---|
| `400` | `invalid_json` | Unreadable body |
| `401` | `unauthorized` | Missing or unknown key |
| `408` | `body_timeout` | Body not received within 10 s |
| `413` | `body_too_large` | Body over 1 MiB |
| `422` | `service_mismatch`, `invalid_*`, `message_too_long`, `embed_too_long`, `text_too_long`, `too_many_components`, `too_many_files`, `duplicate_file_name` | Request refused, nothing was sent |
| `422` | `dm_blocked` | The recipient does not accept messages from the bot |
| `422` | `channel_creation_failed`, `message_send_failed` | Refused by Discord |
| `429` | `rate_limited` | Still rate limited after 3 attempts |
| `500` | `internal_error` | Discord unreachable or unreadable |
| `503` | `module_down` | The module could not start, see [health](#health) |

Only rate limits are retried (waits of 3 s at most). After a `500`, or if the caller gives up before the answer, the
message may have been delivered: sending it again can create a duplicate.

## Configuration

| Variable | Required | Value |
|---|---|---|
| `DISCORD_BOT_TOKEN` | yes | Token of the bot sending the messages |
| `SERVICE_KEYS` | yes | JSON map of service name to key. A different key per service, an empty one never matches |
| `ALERTS_FILE` | no | Path of the activity alert thresholds, see below. No alert while empty |

A missing or invalid value, `SERVICE_KEYS` with a shared key or an unreadable alerts file included, takes the module
down: it is logged as an `error` and the rest of `hub` runs.

The Hub processes 32 requests at a time and the others wait. Each call to Discord times out after 10 s.

## Replicas

One replica is enough for the load, more only bring availability. The 32 requests limit and the activity counters are
per replica, so an alert threshold is reached later when the calls are spread.

A process without `notifications` in `MODULES` has no `/notify` and needs none of the variables above.

## Activity alerts

The thresholds live in a TOML file built from [alerts.example.toml](../../alerts.example.toml). The real one is never
committed, so reading the code does not tell how much can be sent unnoticed. In production, mount it from a secret. An
unreadable file, an unknown key or an unknown service is refused.

Over a sliding window, per calling service:

| Code | Threshold passed |
|---|---|
| `mass_messages` | Messages asked |
| `mass_recipients` | Distinct recipients |
| `mass_same_content` | Recipients of the same content |
| `recipient_flood` | Messages to one recipient |
| `mass_unauthorized` | Requests with a wrong or missing key (all callers together) |

An alert is an `error` log with `severity = "critical"`, shown as `fatal` in Rustrak, at most one per window for a
service and a code. Nothing is blocked. Counters are kept in memory by each replica and start empty.

Every send is logged on stdout (`notification sent`, `notification not delivered`, or `notification outcome unknown`
when the caller gave up) with the service, the type, the recipient and the Discord ids, never the content. Successful
sends are `info` logs: a higher `LOG_LEVEL` hides them. They are not sent to Rustrak.

## Health

`GET /health/notifications`, see [the format](../api.md#module-health).

| Code | Cause | Back up |
|---|---|---|
| `invalid_config` | Missing or invalid variable | After a [restart](../api.md#module-restart) or a new pod with a valid one |
| `setup_failed` | The Discord client could not be built | After a restart of the module |
| `discord_unauthorized` | Discord refuses the bot token | At the next send Discord accepts or refuses for another reason |
| `discord_unreachable` | 3 failed sends without an answer from Discord (network, `5xx`, unreadable) | At the next answer from Discord |

The state comes from the sends: Discord is not called to check it. A replica that sends nothing keeps its last state,
and a wrong token is only seen at the first send.

With `invalid_config` or `setup_failed`, `/notify` answers `503 module_down`.

A [restart](../api.md#module-restart) reads the alerts file again. It puts the state back to `up`, empties the activity
counters, and lets the requests in flight finish.

## Differences with the worker

| Case | Worker | Hub |
|---|---|---|
| `embed.timestamp` | anything `Date.parse` reads | ISO 8601 only, else `422 invalid_embed_timestamp` |
| Embed with nothing left to send (empty `fields`, author or footer link alone) | Discord refuses it | `422 invalid_embed` |
| Embed over 6000 characters in total | Discord refuses it | `422 embed_too_long` |
| Container texts over 4000 characters in total | Discord refuses it | `422 text_too_long` |
| More than 40 components | Discord refuses it | `422 too_many_components` |
| Button URL over 512 characters | Discord refuses it | `422 invalid_button_url` |
| Components beyond the worker's | refused or ignored | see [blocks](#blocks) |
| Body over 1 MiB | accepted | `413 body_too_large` |
| Body not received within 10 s | waits | `408 body_timeout` |
| Discord unreachable or unreadable | `500`, plain text | `500 internal_error`, JSON |
| Call to Discord | no timeout | 10 s timeout |
| Concurrent requests | unlimited | 32, the others wait |
| `SERVICE_KEYS` malformed or with a shared key | every request refused, or first match | module down, `503 module_down` |

The contract test replays answers recorded from the worker. To record them again, compile the worker and run
`node scripts/generate-notify-fixtures.mjs <compiled directory>`.

Statuses: `400` invalid JSON, `401` unauthorized, `422` validation or permanent Discord error, `429` rate limited by
Discord after 3 attempts (`retry_after` capped at 3 s).

## Code

| Path | Role |
|---|---|
| `crates/features/notifications/src/lib.rs` | Route, error mapping |
| `crates/features/notifications/src/validate.rs` | Request, `message` and `embed` validation |
| `crates/features/notifications/src/blocks.rs` | Components validation and message limits |
| `crates/features/notifications/src/auth.rs` | Service keys |
| `crates/features/notifications/src/activity.rs` | Unusual activity alerts |
| `crates/features/notifications/src/health.rs` | Health from the sends |
| `crates/domain/src/message.rs` | Message types |
| `crates/providers/discord` | Conversion to Discord JSON, sending |

`cargo test -p notifications` runs the tests against a fake Discord. `tests/contract.rs` replays the answers recorded
from the former worker.
