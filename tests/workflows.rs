mod sample;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::{TempDir, tempdir};
struct Test(TempDir);
impl Test {
    fn dir(&self) -> &Path {
        self.0.path()
    }
    fn p(&self, x: &str) -> PathBuf {
        self.dir().join(x)
    }
    fn new() -> Self {
        let t = Test(tempdir().unwrap());
        fs::set_permissions(t.dir(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(t.p("secret"), "fixture phrase for tests\n").unwrap();
        fs::set_permissions(t.p("secret"), fs::Permissions::from_mode(0o600)).unwrap();
        t
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_discord-backup"));
        c.current_dir(self.dir())
            .env("HOME", self.dir())
            .env("XDG_DATA_HOME", self.p("data"))
            .env("XDG_CONFIG_HOME", self.p("config"))
            .args(["--passphrase-file", "secret"]);
        c
    }
    fn run(&self, args: &[&str], code: i32) -> Output {
        let o = self.cmd().args(args).output().unwrap();
        assert_eq!(o.status.code(), Some(code), "{o:?}");
        o
    }
    fn saved(&self) -> PathBuf {
        let entries = fs::read_dir(self.p("out")).unwrap().collect::<Vec<_>>();
        assert_eq!(entries.len(), 1);
        entries[0].as_ref().unwrap().path()
    }
    fn backup(&self, partial: bool) -> PathBuf {
        sample::fixture(&self.p("data.zip"), partial);
        self.run(
            &["backup", "--package", "data.zip", "--output", "out"],
            if partial { 2 } else { 0 },
        );
        self.saved()
    }
}
#[test]
fn import_export_and_standalone_unlock() {
    let t = Test::new();
    let path = t.backup(false);
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"DBLENC1\n"));
    assert!(!bytes.windows(5).any(|s| s == b"orbit"));
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(t.p("out")).unwrap().mode() & 0o777, 0o700);
    let mut p = Command::new("gpg")
        .arg("--homedir")
        .arg(t.dir())
        .args([
            "--batch",
            "--pinentry-mode",
            "loopback",
            "--no-symkey-cache",
            "--no-autostart",
            "--passphrase-file",
            "secret",
            "--decrypt",
        ])
        .current_dir(t.dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(&bytes[8..]).unwrap();
    let result = p.wait_with_output().unwrap();
    assert!(result.status.success());
    let d: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(d["status"], "complete");
    assert_eq!(d["guilds"].as_array().unwrap().len(), 24);
    assert_eq!(d["friends"].as_array().unwrap().len(), 36);
    assert_eq!(d["dm-history"].as_array().unwrap().len(), 18);
    assert_eq!(d["group-chats"].as_array().unwrap().len(), 3);
    for k in ["blocked", "incoming", "outgoing"] {
        assert_eq!(d[k].as_array().unwrap().len(), 1)
    }
    assert!(!d.to_string().contains("EXCLUDED"));
    assert!(!t.p("unexpected").exists());
    let args = ["export", path.to_str().unwrap(), "--output", "private"];
    t.run(&args, 0);
    let html = fs::read_to_string(t.p("private/index.html")).unwrap();
    for s in [
        "https://discord.gg/example",
        "contact0",
        "&lt;script&gt;",
        "default-src 'none'",
        "#0000ff",
    ] {
        assert!(html.contains(s), "{s}")
    }
    assert!(!html.contains("<script>"));
    assert!(t.p("private/settings.json").exists());
    t.run(&args, 1);
    assert_eq!(fs::read_to_string(t.p("private/index.html")).unwrap(), html);
}
#[test]
fn partial_survives_rename_and_recovery() {
    let t = Test::new();
    let path = t.backup(true);
    assert!(path.to_str().unwrap().ends_with("-partial.bkup"));
    fs::rename(path, t.p("renamed.bkup")).unwrap();
    let o = t.run(&["inspect", "renamed.bkup"], 0);
    let s = String::from_utf8(o.stdout).unwrap();
    assert!(s.contains("PARTIAL BACKUP") && s.contains("No server data"));
    t.run(&["export", "renamed.bkup", "--output", "private"], 0);
    let s = fs::read_to_string(t.p("private/index.html")).unwrap();
    assert!(s.contains("PARTIAL BACKUP") && s.contains("contact0"));
}
#[test]
fn rejects_damage_and_wrong_password() {
    let t = Test::new();
    let path = t.backup(false);
    let mut bytes = fs::read(&path).unwrap();
    let args = ["export", "bad.bkup", "--output", "dest"];
    bytes.truncate(bytes.len() - 20);
    fs::write(t.p("bad.bkup"), &bytes).unwrap();
    t.run(&args, 1);
    let mut bytes = fs::read(&path).unwrap();
    let pos = bytes.len() / 2;
    bytes[pos] ^= 1;
    fs::write(t.p("bad.bkup"), bytes).unwrap();
    t.run(&args, 1);
    fs::write(t.p("secret"), "another passphrase").unwrap();
    fs::copy(path, t.p("bad.bkup")).unwrap();
    t.run(&args, 1);
    assert!(!t.p("dest").exists());
}
#[test]
fn encrypt_legacy_preserves_input() {
    let t = Test::new();
    let v = json!({"id":5,"name":"legacy","sections":{"folders":"pending"},"settings":"AA==","guilds":[{"id":"bad/","name":"wrong","invite-code":"../../foo"}]});
    let raw = format!("\u{feff}{v}");
    fs::write(t.p("old.bkup"), &raw).unwrap();
    t.run(&["encrypt", "old.bkup", "--output", "out"], 0);
    let p = t.saved();
    assert!(p.to_str().unwrap().ends_with("-partial.bkup"));
    assert_eq!(raw, fs::read_to_string(t.p("old.bkup")).unwrap());
    t.run(&["export", p.to_str().unwrap(), "--output", "page"], 0);
    let html = fs::read_to_string(t.p("page/index.html")).unwrap();
    assert!(!html.contains("discord.gg/") && !html.contains("bad/"))
}
#[test]
fn refuses_unsafe_secret_files_and_bad_inputs() {
    let t = Test::new();
    sample::fixture(&t.p("data.zip"), false);
    let args = ["backup", "--package", "data.zip", "--output", "out"];
    fs::set_permissions(t.p("secret"), fs::Permissions::from_mode(0o644)).unwrap();
    t.run(&args, 1);
    fs::rename(t.p("secret"), t.p("real")).unwrap();
    fs::set_permissions(t.p("real"), fs::Permissions::from_mode(0o600)).unwrap();
    symlink(t.p("real"), t.p("secret")).unwrap();
    t.run(&args, 1);
    fs::write(t.p("data.zip"), b"invalid").unwrap();
    t.run(&args, 1);
    assert!(!t.p("out").exists());
}
#[test]
fn speed_test_cleans_up() {
    let t = Test::new();
    sample::fixture(&t.p("data.zip"), false);
    t.run(&["speed-test", "--package", "data.zip"], 0);
    assert!(!t.p("data/discord-backup-linux").exists())
}
#[test]
fn cli_rejects_bad_choices_and_controls_color() {
    let t = Test::new();
    let mut p = t
        .cmd()
        .args(["--color", "always"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin
        .take()
        .unwrap()
        .write_all(b"maybe\n\n8\n0\n")
        .unwrap();
    let o = p.wait_with_output().unwrap();
    assert!(o.status.success());
    let s = String::from_utf8(o.stdout).unwrap();
    assert!(s.contains("\x1b[") && s.matches("Choose 0").count() == 3);
    let o = t.run(&["--help"], 0);
    assert!(!o.stdout.contains(&27));
    t.run(&["backup", "--package", "x", "--client-id", "1"], 2);
    t.run(&["--color", "sometimes"], 2);
}
#[test]
fn token_prompt_is_exclusive_and_never_takes_a_secret_argument() {
    let t = Test::new();
    for arg in ["--package", "--client-id", "--session-file"] {
        t.run(&["backup", "--prompt-token", arg, "example"], 2);
    }
    for args in [
        vec!["backup", "--prompt-token=example"],
        vec!["backup", "--prompt-token", "example"],
    ] {
        let out = t.run(&args, 2);
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8(out.stderr).unwrap().contains("example"));
    }
    let o = t.run(&["backup", "--prompt-token"], 1);
    let s = String::from_utf8(o.stderr).unwrap();
    assert!(s.contains("terminal"));
    assert!(!t.p("config").exists() && !t.p("data").exists());
}

#[test]
fn token_menu_requires_a_terminal() {
    let t = Test::new();
    let mut child = t
        .cmd()
        .arg("backup")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"3\nfixture\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(stdout.contains("Enter a Discord OAuth2 access token"));
    assert!(!stdout.contains("fixture"));
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("terminal")
    );
    assert_eq!(result.status.code(), Some(1));
}

#[test]
fn signal_keeps_an_authenticated_checkpoint() {
    let t = Test::new();
    sample::fixture(&t.p("data.zip"), false);
    let mut child = t
        .cmd()
        .args(["backup", "--package", "data.zip", "--output", "out"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::{BufRead, BufReader};
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap() > 0 {
        if line.contains("Account ETA") {
            break;
        }
        line.clear()
    }
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(child.id() as i32),
        nix::sys::signal::Signal::SIGINT,
    )
    .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(130));
    let path = t.saved();
    assert!(path.to_string_lossy().ends_with("-partial.bkup"));
    let o = t.run(&["inspect", path.to_str().unwrap()], 0);
    assert!(
        String::from_utf8(o.stdout)
            .unwrap()
            .contains("PARTIAL BACKUP")
    )
}
#[test]
fn desktop_and_timer_stay_local() {
    let t = Test::new();
    t.run(&["install-desktop"], 0);
    assert!(
        fs::read_to_string(t.p("data/applications/discord-backup.desktop"))
            .unwrap()
            .contains("discord-backup")
    );
    t.run(&["schedule", "--session-file", "secret"], 0);
    let s = fs::read_to_string(t.p("config/systemd/user/discord-backup.service")).unwrap();
    assert!(s.contains("--session-file") && !s.contains("fixture phrase"));
    t.run(&["schedule", "--session-file", "secret"], 1);
}
