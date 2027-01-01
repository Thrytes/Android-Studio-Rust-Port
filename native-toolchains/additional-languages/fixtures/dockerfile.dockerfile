FROM rust:1.75 AS builder
WORKDIR /app
COPY . .
ARG APP_NAME=widget
ENV RUST_LOG=info
RUN cargo build --release

FROM debian:bookworm-slim AS runtime
WORKDIR /app
CMD ["./app"]
