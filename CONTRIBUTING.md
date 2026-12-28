# Contributing

Use a recent stable Rust toolchain and GnuPG 2.4+ with OCB support. Run the [local checks](docs/RELEASING.md) before submitting a change.

Keep test fixtures synthetic. Include a regression test for behavior changes and retain legacy backup compatibility. Document changes to the encrypted format and recovery steps. Keep `release-files.txt` synchronized with new source and documentation files.

Review `git diff --cached` before committing. Exclude real data packages, backups, settings, credentials, exports and machine-specific screenshots. See [security guidance](SECURITY.md).

Contributions are licensed under AGPL-3.0-only.
