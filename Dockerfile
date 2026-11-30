FROM rust:1-slim-bookworm AS builder

WORKDIR /build
COPY rust/Cargo.toml rust/Cargo.lock ./
COPY rust/src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim

ENV RUST_LOG=info \
    BASE_DIR=/tmp

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        texlive-latex-base \
        texlive-latex-recommended \
        texlive-lang-cyrillic \
        lmodern \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/stihi-scrap-bot /usr/local/bin/stihi-scrap-bot

HEALTHCHECK --interval=30s --timeout=10s --start-period=10s --retries=3 \
    CMD ["stihi-scrap-bot", "--check"]

CMD ["stihi-scrap-bot"]
