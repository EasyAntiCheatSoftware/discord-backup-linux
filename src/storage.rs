use anyhow::{Context, Result, bail, ensure};
use nix::libc::{O_NOFOLLOW, O_NONBLOCK};
use serde_json::{Value as V, json};
use std::{
    env,
    fs::{DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, tempdir};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;
pub const MAGIC: &[u8] = b"DBLENC1\n";
pub const MAX: usize = 64 * 1024 * 1024;
const MAX_FILE: usize = MAX + 1024 * 1024;
pub const RELATIONS: [&str; 4] = ["friends", "blocked", "incoming", "outgoing"];

pub fn home() -> PathBuf {
    env::home_dir().expect("No home directory")
}
pub fn expand(p: &Path) -> PathBuf {
    p.strip_prefix("~")
        .map(|rest| home().join(rest))
        .unwrap_or_else(|_| p.to_owned())
}
pub fn xdg(key: &str, fallback: &str) -> PathBuf {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}
pub fn data() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("discord-backup-linux")
}
pub fn config() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("discord-backup-linux")
}
pub fn backups() -> PathBuf {
    data().join("backups")
}
pub fn mkdir(p: &Path) -> Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(p)?;
    Ok(())
}
pub fn write(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    mkdir(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)
            .context("Cannot create file. Choose an unused path")?;
    }
    File::open(dir)?.sync_all()?;
    Ok(())
}
pub fn read_file(p: &Path, max: usize, private: bool) -> Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(p)
        .with_context(|| format!("Cannot open {}", p.display()))?;
    let m = f.metadata()?;
    ensure!(m.is_file(), "Select a regular file");
    if private {
        ensure!(
            m.uid() == nix::unistd::getuid().as_raw() && m.mode() & 0o077 == 0,
            "Secret files must belong to you and have mode 0600 or 0400"
        );
    }
    let mut bytes = Vec::new();
    f.take((max + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "File too large");
    Ok(bytes)
}
pub fn secret_file(p: &Path) -> Result<Secret> {
    let mut s = Zeroizing::new(
        String::from_utf8(read_file(p, 4096, true)?).context("Invalid secret file encoding")?,
    );
    while s.ends_with(['\n', '\r']) {
        s.pop();
    }
    ensure!(
        !s.is_empty() && !s.contains(['\n', '\r', '\0']),
        "Expected a single nonempty line in secret file"
    );
    Ok(s)
}
pub fn pass(s: &str, creating: bool) -> Result<()> {
    ensure!(
        !s.is_empty() && s.len() <= 1024 && !s.contains(['\n', '\r', '\0']),
        "Enter a single passphrase of up to 1024 bytes"
    );
    ensure!(
        !creating || s.chars().count() >= 12,
        "Use at least 12 characters"
    );
    Ok(())
}

fn authenticated(stderr: &[u8]) -> bool {
    let status = String::from_utf8_lossy(stderr);
    let lines: Vec<_> = status
        .lines()
        .filter_map(|s| s.strip_prefix("[GNUPG:] "))
        .collect();
    [
        "BEGIN_DECRYPTION",
        "END_DECRYPTION",
        "DECRYPTION_OKAY",
        "GOODMDC",
        "DECRYPTION_INFO 0 9 2",
    ]
    .iter()
    .all(|k| lines.iter().filter(|s| *s == k).count() == 1)
        && lines.iter().filter(|s| s.starts_with("PLAINTEXT ")).count() == 1
}

// GnuPG consumes exactly one line for --passphrase-fd, then reads the binary
// payload from the same anonymous pipe. Only ciphertext is ever staged on disk.
fn gpg(input: &[u8], password: &str, filename: Option<&str>) -> Result<Vec<u8>> {
    pass(password, filename.is_some())?;
    let dir = tempdir()?;
    std::fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let mut cmd = Command::new("gpg");
    cmd.arg("--no-options")
        .arg("--homedir")
        .arg(dir.path())
        .args([
            "--batch",
            "--no-tty",
            "--no-autostart",
            "--no-keyring",
            "--no-symkey-cache",
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--status-fd",
            "2",
            "--output",
            "-",
        ]);
    if let Some(name) = filename {
        cmd.args([
            "--cipher-algo",
            "AES256",
            "--force-ocb",
            "--s2k-mode",
            "3",
            "--s2k-count",
            "65011712",
            "--s2k-digest-algo",
            "SHA512",
            "--compress-algo",
            "none",
            "--set-filename",
            name,
            "--symmetric",
        ]);
    } else {
        cmd.arg("--max-output")
            .arg(MAX.to_string())
            .arg("--decrypt");
    }
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Install GnuPG 2.4 or newer with OCB support")?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| -> Result<_> {
        let sender = scope.spawn(move || -> std::io::Result<()> {
            writeln!(stdin, "{password}")?;
            stdin.write_all(input)
        });
        let reader = scope.spawn(move || {
            let mut out = Vec::new();
            stdout
                .take((MAX_FILE + 1) as u64)
                .read_to_end(&mut out)
                .map(|_| out)
        });
        let log = scope.spawn(move || {
            let mut msg = Vec::new();
            stderr.take(65536).read_to_end(&mut msg).map(|_| msg)
        });
        let start = Instant::now();
        let success = loop {
            if let Some(exit) = child.try_wait()? {
                break exit.success();
            }
            if start.elapsed() >= Duration::from_secs(60) {
                let _ = child.kill();
                child.wait()?;
                bail!("GnuPG timed out");
            }
            thread::sleep(Duration::from_millis(10));
        };
        let out = reader.join().unwrap()?;
        let statuses = log.join().unwrap()?;
        let sent = sender.join().unwrap().is_ok();
        if filename.is_some() {
            ensure!(
                success && sent && !out.is_empty() && out.len() <= MAX_FILE - MAGIC.len(),
                "GnuPG encryption failed. Check GnuPG 2.4+ and OCB support"
            );
        } else {
            ensure!(
                success && sent && out.len() <= MAX && authenticated(&statuses),
                "Cannot unlock backup. Check the passphrase, file integrity and GnuPG support"
            );
        }
        Ok(out)
    })
}
pub fn encrypt(d: &V, pw: &str) -> Result<Vec<u8>> {
    validate(d)?;
    let raw = Zeroizing::new(serde_json::to_vec_pretty(d)?);
    ensure!(raw.len() <= MAX, "Backup exceeds the 64 MiB limit");
    let name = if partial(d) {
        "backup-partial.json"
    } else {
        "backup.json"
    };
    let mut bytes = gpg(&raw, pw, Some(name))?;
    bytes.splice(0..0, MAGIC.iter().copied());
    Ok(bytes)
}
pub fn load(p: &Path, password: impl FnOnce() -> Result<Secret>) -> Result<V> {
    let bytes = read_file(p, MAX_FILE, false)?;
    let data = if let Some(body) = bytes.strip_prefix(MAGIC) {
        gpg(body, &password()?, None)?
    } else {
        bytes
    };
    ensure!(data.len() <= MAX, "Backup exceeds the 64 MiB limit");
    let mut v: V = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .context("Expected a JSON or DBLENC1 backup")?;
    validate(&v)?;
    if partial(&v) {
        mark(&mut v, true)
    }
    Ok(v)
}

pub fn items(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub fn string(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
pub fn id(v: &V) -> Option<String> {
    let s = match v {
        V::String(s) => s.clone(),
        V::Number(n) => n.to_string(),
        _ => return None,
    };
    (s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().ok()? != 0)
        .then_some(s)
}
pub fn code(v: &V) -> Option<&str> {
    let s = v.as_str()?;
    (!s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then_some(s)
}
pub fn partial(d: &V) -> bool {
    d["status"] == "partial"
        || d["interrupted"] == true
        || d["sections"]
            .as_object()
            .is_some_and(|s| s.values().any(|v| v != "saved"))
}
pub fn mark(d: &mut V, incomplete: bool) {
    d["status"] = json!(if incomplete { "partial" } else { "complete" });
    d["recovery_notice"] = json!(if incomplete {
        "PARTIAL BACKUP. Saved entries are usable. Check sections and warnings for missing data, then make a new backup to collect it."
    } else {
        "Complete for the selected source. Check the saved sections and invite validity."
    });
}
pub fn folders(v: &V) -> bool {
    v.is_array()
        && items(v).iter().all(|f| {
            f["guild_ids"].is_array()
                && items(&f["guild_ids"]).iter().all(|x| id(x).is_some())
                && (f["id"].is_null() || id(&f["id"]).is_some())
                && (f["name"].is_null() || f["name"].is_string())
                && (f["color"].is_null() || f["color"].as_u64().is_some_and(|x| x <= 0xffffff))
        })
}
pub fn validate(d: &V) -> Result<()> {
    ensure!(
        id(&d["id"]).is_some() && d["name"].is_string(),
        "Missing account ID or name"
    );
    if let Some(version) = d.get("schema_version") {
        ensure!(version == 1, "Unsupported backup schema")
    }
    for k in ["guilds", "group-chats", "dm-history"] {
        if let Some(v) = d.get(k) {
            ensure!(
                v.is_array() && items(v).iter().all(V::is_object),
                "Invalid {k} entries"
            )
        }
    }
    for k in RELATIONS {
        if let Some(v) = d.get(k) {
            ensure!(
                v.is_array() && items(v).iter().all(|i| id(i).is_some()),
                "Invalid {k} IDs"
            )
        }
    }
    for k in ["bio", "avatar-bytes", "banner-bytes", "settings"] {
        ensure!(d.get(k).is_none_or(V::is_string), "Invalid {k}");
    }
    ensure!(
        d["guild_folders"].is_null() || folders(&d["guild_folders"]),
        "Invalid folder layout"
    );
    ensure!(
        d.get("users").is_none_or(V::is_object) && d.get("warnings").is_none_or(V::is_array),
        "Invalid metadata"
    );
    if let Some(s) = d.get("sections") {
        ensure!(
            s.as_object().is_some_and(|s| s
                .values()
                .all(|x| matches!(string(x), "saved" | "partial" | "pending" | "interrupted"))),
            "Invalid sections"
        )
    }
    ensure!(
        d.get("status")
            .is_none_or(|s| s == "partial" || s == "complete")
            && d.get("interrupted").is_none_or(V::is_boolean),
        "Invalid status"
    );
    for k in ["duration_seconds", "cooldown_seconds"] {
        if let Some(x) = d.get(k) {
            ensure!(time_valid(x), "Invalid {k}")
        }
    }
    if let Some(x) = d.get("performance") {
        ensure!(
            x.is_object()
                && x.get("phase_seconds")
                    .is_none_or(|v| v.as_object().is_some_and(|o| o.values().all(time_valid))),
            "Invalid timings"
        )
    }
    Ok(())
}
fn time_valid(v: &V) -> bool {
    v.as_f64().is_some_and(|n| (0.0..=1e12).contains(&n))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() -> Result<()> {
        let d = json!({"name":"fictional","id":"23","bio":"a".repeat(200000)});
        let pw = "example phrase for tests";
        let dir = tempdir()?;
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )?;
        let path = dir.path().join("sample.bkup");
        let bytes = encrypt(&d, pw)?;
        write(&path, &bytes, false)?;
        assert_eq!(load(&path, || Ok(Secret::new(pw.to_string())))?, d);
        Ok(())
    }
}

#[cfg(test)]
mod validation {
    use super::*;
    #[test]
    fn checks_legacy_schema() {
        for bad in [
            json!({"id":"0"}),
            json!({"friends":["bad"]}),
            json!({"id":true}),
            json!({"guilds":[1]}),
            json!({"settings":null}),
            json!({"schema_version":2}),
            json!({"warnings":"a"}),
            json!({"sections":{"a":"ok"}}),
            json!({"status":"finished"}),
            json!({"interrupted":2}),
            json!({"duration_seconds":-1}),
            json!({"performance":{"phase_seconds":{"a":"b"}}}),
            json!({"guild_folders":[{"color":16777216,"guild_ids":[]} ]}),
        ] {
            let mut d = json!({"id":"11","name":"demo"});
            d.as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(validate(&d).is_err(), "{d}")
        }
    }
    #[test]
    fn input_limits() {
        assert!(pass("short", true).is_err() && pass("short", false).is_ok());
        assert!(pass(&"a".repeat(1025), false).is_err() && pass("secret\nline", false).is_err());
        assert!(id(&json!("18446744073709551616")).is_none());
        assert!(id(&json!("٠١")).is_none() && code(&json!("bad\ncode")).is_none())
    }
    #[test]
    fn rejects_incomplete_status_streams() {
        let s = "[GNUPG:] BEGIN_DECRYPTION\n[GNUPG:] DECRYPTION_INFO 0 9 2\n[GNUPG:] PLAINTEXT 1\n[GNUPG:] DECRYPTION_OKAY\n[GNUPG:] GOODMDC\n[GNUPG:] END_DECRYPTION\n";
        assert!(authenticated(s.as_bytes()));
        assert!(!authenticated(s.replace("GOODMDC", "BADMDC").as_bytes()));
        assert!(!authenticated(s.repeat(2).as_bytes()))
    }
}
