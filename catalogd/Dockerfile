# catalogd image. Build context: this folder (agent-os builds it from the
# llm-agents submodule: `build: ./llm-agents/catalogd`).
FROM rust:1.97.0-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY src ./src
# Embedded by include_str! in src/browse.rs. The runtime image still ships
# only the binary.
COPY browse/index.html browse/app.css ./browse/
COPY browse/dist/app.js ./browse/dist/app.js
RUN cargo build --release --locked

FROM debian:trixie-slim
# git: source mirrors (later slices). python3: runs agent-os's
# unpack_plugins.py, mounted read-only at /opt/agent-os/scripts (spec).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates git python3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10075 --home-dir /nonexistent --shell /usr/sbin/nologin catalogd
COPY --from=build /src/target/release/catalogd /usr/local/bin/catalogd
USER catalogd
ENV CATALOGD_ADDR=0.0.0.0:8075 CATALOGD_CATALOG_DIR=/data/catalog
EXPOSE 8075
ENTRYPOINT ["/usr/local/bin/catalogd"]
