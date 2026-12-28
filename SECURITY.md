# Security and privacy

Report suspected vulnerabilities privately through GitHub if private reporting is enabled. Otherwise open an issue asking for a private contact channel. Never post account data, raw API responses, credentials, backups or recovery pages.

- Choose a long, unique passphrase and keep it separate. The device, shell environment and GnuPG executable must be trusted. Sensitive data exists in process memory and can reach swap or a crash dump.
- The original Discord ZIP, legacy JSON, exported recovery directory and scheduled credentials are plaintext. Keep them private. Existing parent permissions are unchanged.
- Browser sign-in and manual token entry use Discord OAuth2. The hidden `--prompt-token` prompt requires a terminal and uses the supplied access token for this run only. The app never scans for tokens. Only `authorize` explicitly saves a renewable session, which later runs can rotate. Revoke unused grants in Discord.
- The default file location is `~/.local/share/discord-backup-linux/backups`. The sibling timing cache holds numeric samples under hashed account and mode names. Filenames reveal timestamps and partial status.
- Treat imported files as untrusted. Do not rely on partial output from failed decryption. Keep the original encrypted file while verifying an export.
- Bot publishing makes selected information available to the owner, administrators and bot. Permissions can change immediately after verification. Use a trusted private server or keep recovery offline.
- Version 2 uses the same [standalone format](UNLOCK_BACKUP.md) as earlier Linux releases. For data flow and encryption details see [architecture](docs/ARCHITECTURE.md).
