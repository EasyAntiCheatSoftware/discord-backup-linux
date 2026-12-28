# Using Discord Backup Linux

Run `./run.sh` from the source directory. Use `discord-backup` for a packaged installation. The app uses color on a terminal unless `NO_COLOR` is set or `TERM=dumb`. Override with `--color always` or `--color never`.

## Import a data package

Request a [Discord data package](https://support.discord.com/hc/en-us/articles/360004957991-Your-Discord-Data-Package) with account and server information. Include Messages if you want to extract DM contacts and group names. Download the ZIP, then choose **Back up account → Import a Discord data ZIP**. Paste its path, choose a backup passphrase and keep the original private.

```sh
./run.sh backup --package ~/Downloads/package.zip --output ~/Backups/Discord
./run.sh speed-test --package ~/Downloads/package.zip
```

The importer reads account metadata, supported profile images, server indexes and individual server records, and channel metadata. It ignores message bodies, payment details, email, application records and activity logs. The encrypted backup is a recovery subset of the data available when Discord prepared the ZIP. Keep the original ZIP separately if you need other fields.

The expected layout includes `Account/user.json`, `Servers/index.json` or server records, and optional `Messages/<channel>/channel.json` entries. Case differences are supported. A missing server or relationship list creates a partial result. Folders and profile images are optional. No contacts can be inferred from absent channel records. The app reads up to 16 MiB per selected member and 96 MiB of selected content in total. The backup JSON limit is 64 MiB.

## Browser sign-in

1. Create your own application in the [Discord Developer Portal](https://discord.com/developers/applications). Copy the numeric application ID.
2. In OAuth2 settings register `http://127.0.0.1:53417/callback` exactly. Enable **Public Client** for refreshable sessions.
3. Choose **Sign in with Discord**, enter the ID and approve the profile and server-list permissions in your browser. The app prints the link if the browser cannot open. Use the same computer for the redirect.

```sh
./run.sh backup --client-id YOUR_APPLICATION_ID
```

The [OAuth authorization code flow](https://docs.discord.com/developers/topics/oauth2) uses PKCE and requests `identify` and `guilds`. It only reads the [current user and server list](https://docs.discord.com/developers/resources/user) plus available avatar and banner images. It cannot supply your relationships, DM contacts, private settings or arbitrary invites. Use a package for broader coverage. Interactive sign-in does not persist the grant.

## Manual token login

Choose **Back up account → 3 · Enter a Discord OAuth2 access token** or run the following command.

```sh
./run.sh backup --prompt-token
```

Paste your Discord OAuth2 **access token** at the hidden prompt and press Enter. The optional `Bearer ` prefix is accepted. Keep the token out of command arguments, chat and screenshots. The app checks the [current authorization](https://docs.discord.com/developers/topics/oauth2#get-current-authorization-information) for a valid user, expiry and both `identify` and `guilds`. Choose a separate passphrase for the encrypted backup.

This option saves the same server list and available profile images as browser sign-in. It skips browser setup if you already have an access token from an authorized application. It does not accept a Discord client session, bot token, refresh token or application secret. If you have no OAuth2 access token, choose [browser sign-in](#browser-sign-in). For automatic renewal use [scheduled backups](#scheduled-backups).

## Invitations

Existing valid invite codes in older backups and vanity codes present in imported guild records are retained. For new invites during browser sign-in, install your own bot with **View Channel** and **Create Invite** permission in the selected channels. Provide a JSON object mapping server IDs to channel IDs, for example `{"123":"456"}`. Replace both example IDs.

```sh
./run.sh backup --client-id YOUR_APPLICATION_ID --invite-channels channels.json
```

Enter the bot token at the hidden prompt. Review the list and type `CREATE`. Only matching servers and channels are eligible. Each link allows one use within seven days. Failure stops invitation creation and records a warning. A request can succeed even if its response is lost. Inspect existing invitations before retrying. No invitation is created by default, by a speed test or by the scheduler.

## Progress and partial results

The whole-account estimate starts after source selection, account identification and passphrase entry. It excludes package download, sign-in and prompt time. First estimates use the selected workload. Later runs use the median of up to five normalized durations in `timings` beside the default backup directory, keyed by a hash of the account ID and mode. Delete this directory to reset estimates. A long Discord cooldown can extend a run.

The app honors [Discord retry and reset delays](https://docs.discord.com/developers/topics/rate-limits), caps retries, groups cooldown notices over 30 seconds and stops on a required wait over 120 seconds. Unconfirmed POST requests are never automatically repeated after a transport or server failure. A 429 can be retried after the cooldown. Speed tests create temporary ciphertext, skip timing updates and clean up on normal exit.

Ctrl+C requests an encrypted partial save during collection. A hard kill or disk failure can leave only the last successful checkpoint. Partial backups cannot be resumed. Inspect them before collecting a new backup. The summary shows at most three warnings. Recovery and `inspect` show all of them.

## Recovery

```sh
./run.sh recover
./run.sh recover /path/to/folder
./run.sh recover /path/to/file.bkup
./run.sh inspect /path/to/file.bkup
./run.sh export /path/to/file.bkup --output ~/discord-recovery
./run.sh encrypt /path/to/legacy.bkup --output ~/Backups
```

The picker searches the current directory, its `backups` subdirectory, the latest backup location in this session and the XDG default. Press Enter for the newest, D for defaults or 0 to return. You can paste any file or directory path. Encryption of legacy JSON creates a separate file and leaves the original unchanged.

Export requires a new directory. Its offline page shows saved profile files, contacts, invite links, server order, folder colors and warnings. Rebuild folder order manually in Discord. An older frecency block is preserved in `settings.json` when present. There is no supported automatic GIF settings import here. See [standalone decryption](../UNLOCK_BACKUP.md) and [bot recovery](RECOVERY_HUB.md).

## Scheduled backups

Interactive use needs no stored credentials. These commands explicitly save a renewable grant and a plaintext passphrase under `~/.config/discord-backup-linux`. Both files must belong to you and be private. Keep them separate from backups. Protect the device accordingly.

```sh
./run.sh authorize --client-id YOUR_APPLICATION_ID
./run.sh save-passphrase
./run.sh backup --session-file ~/.config/discord-backup-linux/oauth.json \
  --passphrase-file ~/.config/discord-backup-linux/backup-passphrase
./run.sh schedule
```

Review `~/.config/systemd/user/discord-backup.{service,timer}`. The timer follows the user manager and runs daily with up to 15 minutes of jitter. Enable it yourself only after testing the backup.

```sh
systemctl --user daemon-reload
systemctl --user enable --now discord-backup.timer
systemctl --user list-timers discord-backup.timer
```

To migrate from 1.x, disable the old timer with `systemctl --user disable --now discord-backup.timer` and move old units aside before generating replacements. The old raw token file is unused. A private existing passphrase file can be reused. Sign in again if a grant expires or is revoked. Do not run simultaneous jobs with the same refresh file. Regenerate units after moving the executable.

Absolute `XDG_DATA_HOME` and `XDG_CONFIG_HOME` override the defaults. New directories use 0700 and files use 0600. No automatic backup pruning occurs. CLI exit codes are 0 for success, 1 for errors, 2 for partial collection, export warnings or invalid arguments, and 130 for cancellation.
