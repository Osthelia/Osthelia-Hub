# Deployment

## CI

`.github/workflows/ci.yml` runs on pull requests, on `main`, on demand and every Monday (new advisories).

| Job | Content |
|---|---|
| `lint` | Format, clippy, `ingest` dependencies, file headers, shellcheck, actionlint, hadolint |
| `test` | `cargo test` with a PostgreSQL service |
| `deny` | `cargo deny check`, policy in `deny.toml` |
| `image` | Builds the `hub` image and scans it (Trivy, fixable high and critical findings fail) |
| `gitops` | Bumps the staging tag in `Osthelia/GitOps` |

`image` waits for the three checks. On `main`, outside pull requests, it pushes
`ghcr.io/osthelia/osthelia-hub:<commit sha>`. `ingest` has no image yet.

Dependabot proposes updates of the crates, the actions and the base images every week. A new Rust version changes both
`rust-toolchain.toml` and the `Dockerfile`.

## Staging

The `gitops` job is off by default. To enable it:

1. Declare the `ghcr.io/osthelia/osthelia-hub` image in `apps/staging/kustomization.yaml` of `Osthelia/GitOps`, with its
   manifests and secrets.
2. Add the `GITOPS_DEPLOY_KEY` secret to this repository (deploy key with write access to GitOps).
3. Set the repository variable `GITOPS_BUMP` to `true`.

## Production

Promoted by hand in GitOps. The steps to switch from `DiscordNotificationsWorker`, and to turn the tweet watch on, are
in section 9 of [PROJECT.md](../PROJECT.md).

## Runtime

* Port `3000`, probes on `/api/healthz` and `/api/readyz`.
* A rollout succeeds even with a module down: check the [module health](api.md#module-health) after it, and monitor it.
  Do not use these routes as liveness or readiness probes.
* A module can be [restarted](api.md#module-restart) alone once `ADMIN_KEY` is set, keep it in a secret.
* JSON logs on stdout.
* Errors go to Rustrak when `SENTRY_DSN` is set (one project per binary), over HTTPS or HTTP to the host of the DSN.
* `SIGTERM` leaves 20 s to the requests in flight.
* Distroless image running as a non root user.
* `hub` can run with several replicas. To scale modules apart, use one Deployment per group of modules, each with its
  own `MODULES`, replicas and secrets. A Service must only select the pods running the module it exposes, elsewhere its
  routes answer `404`. A new module is added to the `MODULES` of one of them, or it runs nowhere.
* `ingest` is its own binary and scales on its own.
