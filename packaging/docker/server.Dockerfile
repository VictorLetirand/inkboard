# syntax=docker/dockerfile:1
#
# `inkboard-server` as a container image: serves one board of the mounted folder as a shared session. See docs/SERVER.md.
#
#   docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
#   docker run -d -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
#
# No port is published: guests reach the server through a relay. The container runs as user 10001.
#
# With `serve --agent`, an agent draws from inside the container, with the `inkboard-mcp` of this image:
#   docker exec -i <container> inkboard-mcp --root /data --live-file /data/.inkboard-server.live.json

FROM rust:1.99-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p inkboard-server -p inkboard-mcp

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --create-home inkboard \
    && mkdir /data \
    && chown inkboard /data
COPY --from=build /src/target/release/inkboard-server /usr/local/bin/inkboard-server
COPY --from=build /src/target/release/inkboard-mcp /usr/local/bin/inkboard-mcp
USER inkboard
WORKDIR /data
VOLUME /data
ENTRYPOINT ["inkboard-server"]
