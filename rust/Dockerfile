# One program holds the console, its pages, the game data and the bots.
FROM rust:1-slim-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock build.rs ./
COPY src src
COPY pages pages
COPY data data
RUN cargo build --release --locked --bin bedrock-bot

FROM gcr.io/distroless/cc-debian12
COPY --from=build /build/target/release/bedrock-bot /bedrock-bot
ENV CONSOLE_DATA=/data/bots CONSOLE_CONFIG=/data/config.json CONSOLE_SIGN_IN=/data/auth-cache
VOLUME /data
EXPOSE 8440
ENTRYPOINT ["/bedrock-bot"]
