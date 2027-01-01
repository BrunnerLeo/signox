# syntax=docker/dockerfile:1

# ---- Dashboard -------------------------------------------------------------
FROM --platform=$BUILDPLATFORM node:26-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS web
WORKDIR /src
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm test && npm run build

# ---- Server ----------------------------------------------------------------
# musl gives one static binary, so the final image needs no operating system.
FROM rust:1-alpine@sha256:8d4d01b8a90fa378730b35ca7a07c6dae02c95a3b4ca5e4905807206f26ae997 AS server
RUN apk add --no-cache musl-dev gcc make
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p signox-server \
    && cp target/release/signox-server /signox-server \
    && mkdir -p /empty/data /empty/backups

# ---- Image with ffmpeg -------------------------------------------------------
# Optional: `docker build --target with-ffmpeg`. The CMS then converts videos
# that the players cannot show. Larger, and with a shell; the default image
# below has neither.
FROM alpine:3@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e AS with-ffmpeg
RUN apk add --no-cache ffmpeg
COPY --from=server /signox-server /signox-server
COPY --from=web /src/dist /web
COPY --from=server --chown=10001:10001 /empty/ /
ENV SIGNOX_LISTEN=0.0.0.0:8080 \
    SIGNOX_DATA_DIR=/data \
    SIGNOX_WEB_DIR=/web
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8080
STOPSIGNAL SIGTERM
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/signox-server", "healthcheck"]
ENTRYPOINT ["/signox-server"]
CMD ["serve"]

# ---- Image -----------------------------------------------------------------
FROM scratch AS minimal
LABEL org.opencontainers.image.title="Signox CMS" \
      org.opencontainers.image.licenses="MIT"
COPY --from=server /signox-server /signox-server
COPY --from=web /src/dist /web
# Named volumes take over the ownership of these directories.
COPY --from=server --chown=10001:10001 /empty/ /
ENV SIGNOX_LISTEN=0.0.0.0:8080 \
    SIGNOX_DATA_DIR=/data \
    SIGNOX_WEB_DIR=/web
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8080
STOPSIGNAL SIGTERM
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/signox-server", "healthcheck"]
ENTRYPOINT ["/signox-server"]
CMD ["serve"]
