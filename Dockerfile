FROM node:22-slim AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend ./
RUN npm run build

FROM rust:1-slim-trixie AS backend
WORKDIR /src/backend
COPY backend ./
COPY --from=frontend /src/frontend/dist ../frontend/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/backend/target \
    cargo build --release --locked && cp target/release/rustylocker /rustylocker

FROM debian:trixie-slim
RUN useradd --system --uid 10001 locker && install -d -o locker /data
COPY --from=backend /rustylocker /usr/local/bin/rustylocker
USER locker
ENV RL_LISTEN=0.0.0.0:8490 RL_DATA=/data
VOLUME /data
EXPOSE 8490
CMD ["rustylocker"]
