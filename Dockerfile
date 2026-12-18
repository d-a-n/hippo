# Hippo daemon. The listen address is not loopback, so set HIPPO_AUTH_TOKEN
# or mount a config that defines [[server.tokens]].
FROM rust:1.99-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p memory-cli

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/hippo /usr/local/bin/hippo
EXPOSE 8765
VOLUME /data
ENV HIPPO_VAULT=/data
CMD ["hippo", "serve", "--bind", "0.0.0.0:8765"]
