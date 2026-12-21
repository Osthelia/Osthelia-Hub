# Osthelia-Hub — Dockerfile
#
# @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
# @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
# @link      https://github.com/Osthelia/Osthelia-Hub

# Image of the `hub` binary.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /app
COPY . .
RUN cargo build --release --locked -p hub

# No shell or package manager at runtime. CA roots are compiled into the binary.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /app/target/release/hub /usr/local/bin/hub
EXPOSE 3000
# Exec form: hub is PID 1 and receives SIGTERM directly.
ENTRYPOINT ["/usr/local/bin/hub"]
