# This Alpine image supplies the build tools. rust-toolchain.toml selects the
# compiler, even when the builder comes with an older compatible Rust release.
FROM docker.io/library/rust:1.100.0-alpine3.24@sha256:8d0e82abfdf9a38071e07cabc5afba4ddbe077631a80e4e742a760c38beadc33 AS build
RUN apk add --no-cache binutils=2.45.1-r1 build-base=0.5-r4 linux-headers=7.0.0-r1
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
RUN rustup toolchain install --no-self-update && rustup show active-toolchain
COPY crates/stackwatch/ ./crates/stackwatch/
COPY migrations/ ./migrations/
ENV SQLX_OFFLINE=true
RUN set -eu; \
    cargo build --locked --release --target x86_64-unknown-linux-musl -p stackwatch; \
    binary=target/x86_64-unknown-linux-musl/release/stackwatch; \
    readelf -W -l "$binary" > /tmp/stackwatch-elf; \
    readelf -W -d "$binary" >> /tmp/stackwatch-elf; \
    if grep -Eq '[[:space:]]INTERP[[:space:]]|\(NEEDED\)' /tmp/stackwatch-elf; then \
        echo "StackWatch must have no ELF interpreter or shared library dependencies" >&2; \
        exit 1; \
    fi

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5
COPY --from=build /src/target/x86_64-unknown-linux-musl/release/stackwatch /stackwatch
USER 65532:65532
ENTRYPOINT ["/stackwatch"]
