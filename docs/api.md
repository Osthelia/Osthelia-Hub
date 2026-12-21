# HTTP contracts

Both binaries answer `/health`, `/api/healthz` and `/api/readyz` with `{"ok":true}`. An unknown path or method answers
`404` with `{"ok":false,"error":"not_found"}`.

## Module health

`hub` answers `/health/<module>` for each of its modules.

| State | Status | Body |
|---|---|---|
| Working | `200` | `{"ok":true,"status":"up"}` |
| Not enabled, or not run by this process | `200` | `{"ok":true,"status":"off"}` |
| Not working | `503` | `{"ok":false,"status":"down","error":"<code>"}` |

The probes above stay `200` while a module is down, so the others keep being served. Watch these routes to be told of
one. Each replica answers for itself.

## Module restart

`POST /modules/<module>/restart` with `Authorization: Bearer <ADMIN_KEY>` builds one module again, without restarting
`hub` or touching the others. The routes do not exist while `ADMIN_KEY` is empty.

```bash
curl -X POST http://localhost:3000/modules/<module>/restart -H "Authorization: Bearer $ADMIN_KEY"
```

It answers like the [health route](#module-health) of the module, with its state right after the restart. A wrong or
missing key is `401 unauthorized`, an unknown module `404 not_found`.

A module the process does not run stays `off`. A restart reads the settings again, but the environment of a running process does not change: a wrong variable needs a
new pod. Files are read again. A restart reaches one replica, call each pod to restart them all.

## Modules

The routes, codes and contracts of a module are in its own document:

- [Discord notifications](modules/discord-notifications.md)
- [Tweet watch](modules/tweet-watch.md)
