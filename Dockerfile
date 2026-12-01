# Headless Bonfire (hub role / NAS). The desktop app is built with `cargo tauri build` in app/.
FROM node:24-bookworm-slim AS ui
WORKDIR /src/ui
COPY ui/package.json ui/package-lock.json ./
RUN npm ci
COPY ui/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY crates ./crates
COPY --from=ui /src/ui/build ./ui/build
RUN cargo build --release -p bonfire

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /data bonfire
COPY --from=build /src/target/release/bonfire /usr/local/bin/bonfire
USER bonfire
ENV BONFIRE_HOME=/data BONFIRE_BIND=0.0.0.0 BONFIRE_PORT=21465
VOLUME ["/data"]
EXPOSE 21465
ENTRYPOINT ["bonfire"]
CMD ["serve", "--hub", "--no-scan"]
