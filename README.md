<div align="center">

# Discord Backup Linux

Encrypted Discord account backups and guided recovery on Linux. Inspired by [ItsChasa's Discord-Backup](https://github.com/itschasa/Discord-Backup).

[![Offline checks](https://github.com/EasyAntiCheatSoftware/discord-backup-linux/actions/workflows/check.yml/badge.svg)](https://github.com/EasyAntiCheatSoftware/discord-backup-linux/actions/workflows/check.yml)
![Linux](https://img.shields.io/badge/Platform-Linux-1793D1?logo=linux&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-2024-CE6842?logo=rust&logoColor=white)
[![AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-8b5cf6)](LICENSE)

**[Quick start](#quick-start) · [Backup sources](#back-up) · [Unlock a backup](UNLOCK_BACKUP.md) · [Usage guide](docs/USAGE.md)**

![Demo of the Rust terminal app saving an encrypted Discord package](docs/screenshots/demo.gif)

</div>

## Quick start

On Arch Linux, build the Rust app and open the menu.

```sh
sudo pacman -S --needed base-devel rust gnupg git
git clone https://github.com/EasyAntiCheatSoftware/discord-backup-linux.git
cd discord-backup-linux
./run.sh
```

The first run compiles the program. Other Linux distributions need a recent stable Rust toolchain, a C toolchain and GnuPG 2.4+ with OCB support. Run `./run.sh install-desktop` to add the app to your applications menu. For a native Arch package, use [the build guide](docs/RELEASING.md).

[Main menu](docs/screenshots/menu.png) · [Completed backup](docs/screenshots/backup.png) · [Partial backup](docs/screenshots/warnings.png)

## Back up

Choose **1 · Back up account** and select a source.

| Source | What you get |
| --- | --- |
| [Discord data ZIP](https://support.discord.com/hc/en-us/articles/360004957991-Your-Discord-Data-Package) | Offline import of your profile, relationships, server list, folders, DM contacts and groups where present. Leave the ZIP intact. |
| [Sign in with Discord](docs/USAGE.md#browser-sign-in) | A fresh server list and available profile images. Requires your Discord application ID and a one-time redirect setup. |
| [Enter a Discord OAuth2 access token](docs/USAGE.md#manual-token-login) | The same online backup using a hidden prompt. Requires `identify` and `guilds`. The app keeps the token in memory for this run only. |

**Coming from 1.x?** Existing encrypted and legacy JSON backups still open. Manual login accepts OAuth2 access tokens only. Session scanning, Discord client session tokens and private settings writes are retired. Old schedules need [new credentials and units](docs/USAGE.md#scheduled-backups).

The app shows an account estimate before collection and keeps up to five timing samples per account and mode. Files go to `~/.local/share/discord-backup-linux/backups` by default. [Optional bot-created invitations](docs/USAGE.md#invitations) require an explicit channel list and confirmation.

> [!IMPORTANT]
> Choose a passphrase of at least 12 characters. Keep it separate from the backup. There is no reset. The original Discord ZIP still contains personal data after import.

## Recover

Choose **2 · Recover a backup**. Pick a recent file, enter a different folder or paste a file path. Unlock once, then choose a recovery method.

- **Offline page** — Find profiles and saved invitations, extract profile files and view server folders. Legacy GIF settings can be exported as raw data.
- **[Private bot hub](docs/RECOVERY_HUB.md)** — Organize saved links in a trusted server. You join servers, add friends and make profile changes in Discord.
- **Details and warnings** — Check what was saved. Interrupted runs keep a usable encrypted `-partial.bkup` when a checkpoint succeeds. The decrypted status follows the file even if you rename it.

**Switching computers?** Copy the encrypted file. The [standalone unlock guide](UNLOCK_BACKUP.md) covers Linux, macOS and Windows using GnuPG and your passphrase.

## Command line

```sh
./run.sh backup --package ~/Downloads/package.zip
./run.sh backup --prompt-token
./run.sh recover /path/to/backups
./run.sh inspect /path/to/file.bkup
./run.sh export /path/to/file.bkup --output ~/discord-recovery
./run.sh --help
```

Use `discord-backup` in place of `./run.sh` after installing the Arch package.

[Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Architecture](docs/ARCHITECTURE.md) · [Checks](docs/REVIEW.md) · [Security](SECURITY.md) · [Attribution](NOTICE)
