# Builds the Linux amd64 `mayday-server` binary for vpn/moscow (Debian 13).
# Shared crates come from robonen/ecosystem via --build-context:
#
#   docker build --platform linux/amd64 --build-context ecosystem=../../ecosystem \
#     --target artifact --output type=local,dest=./dist .
#
FROM rust:1.100-bookworm AS builder

WORKDIR /src/ecosystem
COPY --from=ecosystem Cargo.toml ./
COPY --from=ecosystem crates crates

WORKDIR /src/mayday/server
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY src src

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/mayday/server/target \
    cargo build --release --locked \
    && cp target/release/mayday-server /usr/local/bin/mayday-server

FROM scratch AS artifact
COPY --from=builder /usr/local/bin/mayday-server /mayday-server
