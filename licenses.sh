#!/bin/sh
# Тексты лицензий библиотек, которые вошли в бинарник: licenses.sh <target> <каталог>
set -eu
target=$1 out=$2
mkdir -p "$out/zlib" "$out/rust-std"
cargo tree --locked --offline -e normal --target "$target" --prefix none -f '{p}' | sed 's/ (.*//' | sort -u | grep -v '^v8tool ' > /tmp/crates
while read -r name ver; do
    src=$(echo /usr/local/cargo/registry/src/*/"$name-${ver#v}")
    to="$out/$name-${ver#v}"
    mkdir "$to"
    find "$src" -maxdepth 1 -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'unlicense*' -o -iname 'notice*' \) -exec cp {} "$to/" \;
    [ -n "$(ls "$to")" ] || { echo "нет текста лицензии: $name $ver"; exit 1; }
done < /tmp/crates
cp "$(find /usr/local/cargo/registry/src/*/libz-sys-*/src/zlib -maxdepth 1 -name LICENSE | head -1)" "$out/zlib/"
cp /usr/local/rustup/toolchains/*/share/doc/rust/COPYRIGHT-library.html "$out/rust-std/"
