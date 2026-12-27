# Multi-stage minimal headless Marmor HTTP microservice (two static programs in an empty image, about 31 MB)
# Rust on Alpine links musl statically by itself; asking for it again breaks the build of proc macros.
FROM rust:1.83-alpine AS builder
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY grammar ./grammar
COPY SKILL.md ./
COPY skills ./skills
RUN RUSTFLAGS="--remap-path-prefix=/root=/home" \
    cargo build --locked --profile static-release -p marmor-server -p marmor-cli

FROM scratch
COPY --from=builder /src/target/static-release/marmor-server /marmor-server
COPY --from=builder /src/target/static-release/marmor /marmor
ENV MARMOR_BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/marmor-server"]
