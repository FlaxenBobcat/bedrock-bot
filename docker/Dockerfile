# One program holds the console, its pages, the game data and the bots.
FROM rust:1-slim-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY assets assets
RUN cargo build --release --locked --bin bedrock-bot
# The licences of the packages, Rust and the game's data go along in the image, next to our own.
COPY LICENSE /licenses/bedrock-bot.txt
RUN cd "$CARGO_HOME"/registry/src/* \
    && find . -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' -o -iname 'copyright*' \) -exec cp --parents -t /licenses {} + \
    && cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" /licenses/rust.html \
    && { printf 'minecraft-data\nCopyright (c) PrismarineJS\n\n'; cat /build/assets/windows/mit.txt; } > /licenses/minecraft-data.txt \
    && { printf 'three.js\nCopyright (c) 2010-2026 three.js authors\n\n'; cat /build/assets/windows/mit.txt; } > /licenses/three.txt

FROM gcr.io/distroless/cc-debian12
COPY --from=build /build/target/release/bedrock-bot /bedrock-bot
COPY --from=build /licenses /licenses
# Other computers open the page, and Docker starts and stops the program.
ENV CONSOLE_OUTSIDE=1
ENV CONSOLE_DATA=/data/bots CONSOLE_CONFIG=/data/config.json CONSOLE_SIGN_IN=/data/auth-cache
VOLUME /data
EXPOSE 8440
ENTRYPOINT ["/bedrock-bot"]
