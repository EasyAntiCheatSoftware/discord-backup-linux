#!/bin/sh
set -eu
cd "$(dirname -- "$0")"
pkg=discord-backup-linux
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
archive="$pkg-$version.tar.gz"
mkdir -p dist/arch
# Only source files from the release list enter the build directory.
bsdtar -czf "dist/arch/$archive" -s ",^,$pkg-$version/," -T release-files.txt
digest=$(sha256sum "dist/arch/$archive" | cut -d ' ' -f1)
sed "s/@SOURCE_SHA256@/$digest/;s/@VERSION@/$version/" packaging/arch/PKGBUILD > dist/arch/PKGBUILD
cd dist/arch
exec makepkg --force "$@"
