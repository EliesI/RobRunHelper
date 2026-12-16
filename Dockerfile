FROM rust:1-slim-bookworm
RUN rustup component add clippy rustfmt
ENV CARGO_HOME=/cargo CARGO_TARGET_DIR=/work/target
RUN mkdir -p /cargo/registry /work/target && chown -R 1000:1000 /cargo /work
WORKDIR /work
