# Статические сборки для Linux (musl): работают в любом дистрибутиве.
#   docker buildx build --platform linux/amd64 -o dist .
#   docker buildx build --platform linux/arm64 -o dist .
# Windows x86_64 (кросс-сборка MinGW, тесты проходят в Linux):
#   docker buildx build --target windows -o dist .
FROM rust:1-alpine AS src
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/lib.rs && echo 'fn main() {}' > src/main.rs && cargo fetch --locked
COPY src src
COPY tests tests
COPY examples examples

FROM src AS test
RUN cargo test --locked --offline -j4 && touch /tests-passed

FROM src AS release
RUN CARGO_PROFILE_RELEASE_STRIP=true cargo build --release --locked --offline -j4
COPY README.md LICENSE-MIT LICENSE-APACHE licenses.sh ./
RUN set -eu; \
    out=/out/v8tool-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)-linux-$(uname -m); \
    mkdir -p "$out"; \
    cp target/release/v8tool README.md LICENSE-MIT LICENSE-APACHE "$out/"; \
    sh licenses.sh "$(rustc -vV | sed -n 's/^host: //p')" "$out/licenses"
COPY --from=test /tests-passed /tests-passed
RUN cd /out && for d in *; do tar czf "$d.tar.gz" "$d" && sha256sum "$d.tar.gz" > "$d.tar.gz.sha256" && rm -r "$d"; done

# Окно для Windows. Версия общая с v8tool: оболочка проверяет её при запуске.
FROM mcr.microsoft.com/dotnet/sdk:9.0 AS ui
WORKDIR /src
COPY Cargo.toml .
COPY windows windows
RUN dotnet build windows -c Release -o /out -p:Version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# Debian: в Alpine для arm64 нет пакета mingw-w64-gcc.
FROM rust:1-slim AS windows-build
RUN apt-get update && apt-get install -y --no-install-recommends gcc-mingw-w64-x86-64 zip nsis && rustup target add x86_64-pc-windows-gnu
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY tests tests
COPY examples examples
RUN cargo fetch --locked
RUN CARGO_PROFILE_RELEASE_STRIP=true cargo build --release --locked --offline -j4 --target x86_64-pc-windows-gnu
COPY README.md LICENSE-MIT LICENSE-APACHE licenses.sh ./
COPY --from=ui /out/ ui/
COPY windows/setup.nsi .
RUN set -eu; \
    out=/out/v8tool-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)-windows-x86_64; \
    mkdir -p "$out"; \
    cp ui/v8tool-ui.exe ui/v8tool-ui.exe.config target/x86_64-pc-windows-gnu/release/v8tool.exe README.md LICENSE-MIT LICENSE-APACHE "$out/"; \
    sh licenses.sh x86_64-pc-windows-gnu "$out/licenses"
COPY --from=test /tests-passed /tests-passed
RUN set -eu; cd /out; d=$(ls); v=${d#v8tool-}; \
    makensis -V2 -WX -INPUTCHARSET UTF8 -DVERSION="${v%%-*}" -DFROM="/out/$d" -DOUT="/out/$d-setup.exe" /src/setup.nsi; \
    zip -qr "$d.zip" "$d"; rm -r "$d"; \
    for f in *; do sha256sum "$f" > "$f.sha256"; done

FROM scratch AS windows
COPY --from=windows-build /out/ /

FROM scratch
COPY --from=release /out/ /
