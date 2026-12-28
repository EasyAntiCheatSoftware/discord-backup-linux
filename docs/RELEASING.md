# Build and test

On Arch, install `base-devel`, `rust`, `gnupg`, `git` and `desktop-file-utils`. Install Rust's formatter and Clippy if your toolchain packages them separately. Run these from the repository root.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
target/release/discord-backup --version
desktop-file-validate packaging/discord-backup.desktop
```

## Arch package

Run as a regular user with makepkg configured.

```sh
./build-arch.sh
sudo pacman -U dist/arch/discord-backup-linux-2.1.0-1-*.pkg.tar.zst
```

The script stages only files named in `release-files.txt` and fills the version and checksum in `packaging/arch/PKGBUILD`. The package builds from Cargo.lock and runs the Rust tests. The package includes a desktop entry. Earlier bundled builds in `builds/` belong to the Python releases.

## Terminal images

Install JetBrains Mono or supply the path to another monospace TrueType font as the second argument. Run from a clean checkout after the release build.

```sh
cargo run --locked --example screenshots -- target/release/discord-backup
```

The Rust example runs the CLI in a temporary home with a generated fixture and renders the output into `docs/screenshots`. Review the PNGs and GIF before publishing. No desktop capture is needed.
