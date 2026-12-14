# Der echo-Server als Container (echo-336). Gebaut wird auf Debian 12, damit
# die Datei mit glibc 2.36 auskommt; dieselbe Datei haengt der
# Release-Workflow auch einzeln ans Release.
#
#   docker run -d -p 9988:9988/udp -v echo-data:/data ghcr.io/nhh/echo-server
#
# Name und Passwort einmal setzen: dieselbe Zeile mit `--name ...` bzw.
# `--password ...` am Ende; beides bleibt in /data gespeichert.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
# Die Toolchain kommt aus rust-toolchain.toml.
RUN cargo build --release --locked -p echo-server \
 && cp target/release/echo-server /echo-server \
 && mkdir /data

# Nur libc wird gebraucht; distroless bringt keine Shell mit und laeuft als
# Nutzer ohne Rechte (65532).
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /echo-server /usr/local/bin/echo-server
COPY --from=build --chown=65532:65532 /data /data
VOLUME /data
EXPOSE 9988/udp
ENTRYPOINT ["/usr/local/bin/echo-server", "--data", "/data"]
