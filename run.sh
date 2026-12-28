#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
bin="$root/target/release/discord-backup"
if [ ! -x "$bin" ] || [ "$root/Cargo.toml" -nt "$bin" ] || [ "$root/Cargo.lock" -nt "$bin" ] ||
   [ -n "$(find "$root/src" "$root/packaging/discord-backup.desktop" -newer "$bin" -print -quit)" ]; then
    cargo build --manifest-path "$root/Cargo.toml" --target-dir "$root/target" --release --locked
fi
exec "$bin" "$@"
