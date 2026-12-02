# syntax=docker/dockerfile:1
#
# `inkboard-server` as a container image: serves one board of the mounted folder as a shared session. See docs/SERVER.md.
#
#   docker build -f packaging/docker/server.Dockerfile -t inkboard-server .
#   docker run -d -v "$PWD/boards:/data" inkboard-server serve plan.inkboard --create
#
# No port is published: guests reach the server through a relay. The container runs as user 10001.
#
# With `serve <folder> --http 0.0.0.0:8090`, a home page behind a password; the web client of this version is in
# /usr/share/inkboard/web (--web-dir). Publish it on the loopback of the host only, `-p 127.0.0.1:8090:8090`: docs/SERVER.md.
#
# With `serve --agent`, an agent draws from inside the container, with the `inkboard-mcp` of this image:
#   docker exec -i <container> inkboard-mcp --root /data --live-file /data/.inkboard-server.live.json

# The web client, built as the published page is (.github/workflows/pages.yml).
FROM rust:1.100-bookworm AS web
RUN apt-get update && apt-get install -y --no-install-recommends clang lld llvm
# Trunk 0.22.0: on x86_64 the published binary, checked against its SHA-256; elsewhere built from the registry.
RUN if [ "$(uname -m)" = x86_64 ]; then \
      curl -fsSL -o /tmp/trunk.tar.gz https://github.com/trunk-rs/trunk/releases/download/v0.22.0/trunk-x86_64-unknown-linux-gnu.tar.gz \
      && echo "f78c1989240c56592d8cfc4df5cc27399a3ff66a3f9cc819e16f1e3d809ce7c2  /tmp/trunk.tar.gz" | sha256sum -c - \
      && tar -xzf /tmp/trunk.tar.gz -C /usr/local/bin trunk; \
    else \
      cargo install trunk --version 0.22.0 --locked; \
    fi
RUN rustup target add wasm32-unknown-unknown
WORKDIR /src
COPY . .
ENV CC_wasm32_unknown_unknown=clang AR_wasm32_unknown_unknown=llvm-ar
RUN bash scripts/build_web.sh

FROM rust:1.100-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p inkboard-server -p inkboard-mcp

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 --create-home inkboard \
    && mkdir /data \
    && chown inkboard /data
COPY --from=build /src/target/release/inkboard-server /usr/local/bin/inkboard-server
COPY --from=build /src/target/release/inkboard-mcp /usr/local/bin/inkboard-mcp
COPY --from=web /src/crates/inkboard-app/web/dist /usr/share/inkboard/web
USER inkboard
WORKDIR /data
VOLUME /data
# only listened on with `--http`
EXPOSE 8090
ENTRYPOINT ["inkboard-server"]
