# How the Rust app works

`src/main.rs` parses the command line and dispatches interactive actions. `ui.rs` owns terminal echo, prompts, colors and cancellation. The `run.sh` wrapper builds the release executable on first use and after source changes. The executable itself needs GnuPG for encryption and decryption.

## Collection

- `package.rs` reads selected entries from the original Discord ZIP into recovery fields. It never unpacks archive paths onto the filesystem.
- `oauth.rs` binds a loopback listener for a short-lived PKCE sign-in. `api.rs` separates read-only Bearer requests from bot writes. Requests target fixed HTTPS origins with redirects disabled. CDN requests omit authorization.
- `backup.rs` creates schema version 1 JSON. Pending sections are marked until their work succeeds. It keeps an encrypted checkpoint after the server stage, refreshes it during longer imports and invitation work and saves on handled interruption. A final complete file loses its partial suffix only after successful encryption.

## Persistence

`storage.rs` checks legacy data, file permissions and size bounds. Backups have an eight-byte `DBLENC1\n` wrapper followed by a password-encrypted OpenPGP message. GnuPG runs in a temporary home. The first line of the private input pipe is the passphrase. The remaining bytes carry the payload. No shell is involved.

Encryption uses AES-256/OCB with iterated salted SHA-512 S2K and a count of 65,011,712. Decryption requires successful exit and one authenticated message with the expected status records. The app discards failed output. Atomic writes use a private temporary file, fsync and rename. Finalization uses a no-clobber hard link in the same directory. Use a Linux filesystem supporting hard links and Unix permissions.

## Recovery

`recovery.rs` reads the authenticated status even for renamed files. HTML text is escaped and only local images and fixed-origin Discord links are generated. `hub.rs` checks the destination again after confirmation and permissions before messages. `install.rs` writes desktop entries and optional systemd user units. See [security boundaries](../SECURITY.md).
