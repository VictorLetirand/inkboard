# syntax=docker/dockerfile:1
#
# `inkboard-server` as a container image: serves one board of the mounted folder as a shared session. See docs/SERVER.md.
#
#   docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
#   docker run -d -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
#
# No port is published: guests reach the server through a relay. The container runs as user 10001.

FROM rust:1.99-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p inkboard-server

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --create-home inkboard \
    && mkdir /data \
    && chown inkboard /data
COPY --from=build /src/target/release/inkboard-server /usr/local/bin/inkboard-server
USER inkboard
WORKDIR /data
VOLUME /data
ENTRYPOINT ["inkboard-server"]
