# Build the frontend, then the server, and run them on a slim image.
FROM node:20-bookworm-slim AS frontend
WORKDIR /app/frontend
COPY frontend/package.json frontend/package-lock.json* ./
RUN npm install
COPY frontend/ ./
RUN npm run build

FROM rust:1.83-bookworm AS server
WORKDIR /app
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git \
    && rm -rf /var/lib/apt/lists/*

# The engine is a separate binary. Install it at build time so the container
# can start projects without extra steps.
RUN curl -sSL https://get.xiaoguang126.com/install.sh | sh \
    && ln -sf /root/.local/bin/agentdeck /usr/local/bin/agentdeck

WORKDIR /app
COPY --from=server /app/target/release/agentdeck-web /usr/local/bin/agentdeck-web
COPY --from=frontend /app/frontend/dist /app/frontend/dist

ENV HOST=0.0.0.0 PORT=8787 AGENTDECK_WEB_STATIC=/app/frontend/dist
EXPOSE 8787
CMD ["agentdeck-web"]
