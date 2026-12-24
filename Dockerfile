# Статические сборки для Linux (musl): работают в любом дистрибутиве.
#   docker buildx build --platform linux/amd64 -o dist .
#   docker buildx build --platform linux/arm64 -o dist .
FROM rust:1-alpine AS src
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && touch src/lib.rs && echo 'fn main() {}' > src/main.rs && cargo fetch --locked
COPY src src
COPY tests tests

FROM src AS test
RUN cargo test --locked --offline -j4 && touch /tests-passed

FROM src AS release
RUN CARGO_PROFILE_RELEASE_STRIP=true cargo build --release --locked --offline -j4
COPY README.md LICENSE-MIT LICENSE-APACHE ./
# Тексты лицензий библиотек, которые вошли в бинарник.
RUN set -eu; \
    out=/out/v8tool-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)-linux-$(uname -m); \
    mkdir -p "$out/licenses"; \
    cp target/release/v8tool README.md LICENSE-MIT LICENSE-APACHE "$out/"; \
    cargo tree --locked --offline -e normal --prefix none -f '{p}' | sed 's/ (.*//' | sort -u | grep -v '^v8tool ' | \
    while read -r name ver; do \
        d=$(echo /usr/local/cargo/registry/src/*/"$name-${ver#v}"); \
        mkdir "$out/licenses/$name-${ver#v}"; \
        find "$d" -maxdepth 1 -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'unlicense*' -o -iname 'notice*' \) -exec cp {} "$out/licenses/$name-${ver#v}/" \; ; \
        rmdir "$out/licenses/$name-${ver#v}" 2>/dev/null && { echo "нет текста лицензии: $name $ver"; exit 1; } || true; \
    done; \
    mkdir "$out/licenses/zlib" "$out/licenses/rust-std"; \
    cp "$(find /usr/local/cargo/registry/src/*/libz-sys-*/src/zlib -maxdepth 1 -name LICENSE | head -1)" "$out/licenses/zlib/"; \
    cp /usr/local/rustup/toolchains/*/share/doc/rust/COPYRIGHT-library.html "$out/licenses/rust-std/"
COPY --from=test /tests-passed /tests-passed
RUN cd /out && for d in *; do tar czf "$d.tar.gz" "$d" && sha256sum "$d.tar.gz" > "$d.tar.gz.sha256" && rm -r "$d"; done

FROM scratch
COPY --from=release /out/ /
