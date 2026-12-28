# Verification notes

The Rust suite runs with generated data, isolated directories and local GnuPG. Use the [build and test commands](RELEASING.md) to reproduce it.

| Area | Coverage |
| --- | --- |
| Encryption | Round trips, standalone GnuPG unlock, damaged and truncated ciphertext, wrong passphrases, incomplete status streams |
| Storage | Secret-file permissions, symlink rejection, legacy JSON, output collision handling and partial state after rename |
| Collection | ZIP selection, excluded message content and account fields, SIGINT checkpoint, speed-test cleanup, separate ETA history |
| Discord boundary | OAuth callback state and issuer, read-only grants, pagination, cooldown calculations and invitation destination |
| Recovery | Escaped HTML, profile and invite links, bot message limits, mention suppression, permission changes and server changes |
| Desktop | CLI validation, color handling, launcher and scheduling files in an isolated home |

No test logs into a real account or writes to a real Discord server. The tests cannot confirm a particular application's grant configuration, availability of individual Discord package fields, or permissions in a live server. GnuPG interoperability is tested on Linux. Windows and macOS instructions are provided for standalone recovery.
