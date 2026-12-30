ARG RUST
FROM rust:${RUST}-slim-trixie
RUN apt-get update && apt-get install -y --no-install-recommends fonts-dejavu-core procps zsh
RUN rustup target add $(uname -m)-unknown-linux-musl
