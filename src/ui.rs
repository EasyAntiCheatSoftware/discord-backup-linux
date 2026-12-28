use crate::storage::{Secret, expand, pass, secret_file};
use anyhow::{Result, bail, ensure};
use clap::ValueEnum;
use nix::{
    poll::{PollFd, PollFlags, poll},
    sys::termios::{self, LocalFlags, SetArg, Termios},
};
use std::{
    io::{self, IsTerminal, Write},
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub static CANCEL: AtomicBool = AtomicBool::new(false);
static COLORS: AtomicBool = AtomicBool::new(false);
#[derive(ValueEnum, Clone, Copy)]
pub enum Color {
    Auto,
    Always,
    Never,
}
pub fn init(color: Color) -> Result<()> {
    COLORS.store(
        match color {
            Color::Always => true,
            Color::Never => false,
            Color::Auto => {
                io::stdout().is_terminal()
                    && std::env::var_os("NO_COLOR").is_none()
                    && std::env::var("TERM").as_deref() != Ok("dumb")
            }
        },
        Ordering::Relaxed,
    );
    for sig in [nix::libc::SIGINT, nix::libc::SIGTERM] {
        signal_hook::flag::register(sig, &CANCEL)?;
    }
    Ok(())
}
pub fn cancelled() -> bool {
    CANCEL.load(Ordering::Relaxed)
}
pub fn check() -> Result<()> {
    ensure!(!cancelled(), "Cancelled");
    Ok(())
}
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
pub fn tint(n: u8, s: &str) -> String {
    if COLORS.load(Ordering::Relaxed) {
        format!("\x1b[{n}m{s}\x1b[0m")
    } else {
        s.to_owned()
    }
}
pub fn brand() {
    println!(
        "\n  {}  {}    {}\n  {}",
        tint(96, "◆"),
        tint(97, "Discord Backup"),
        tint(90, concat!("Linux  /  v", env!("CARGO_PKG_VERSION"))),
        tint(
            90,
            "────────────────────────────────────────────────────────────"
        )
    );
}
pub fn menu(lines: &[(&str, &str)]) {
    for (n, item) in lines {
        println!("  {}   {item}", tint(94, n))
    }
    println!()
}
pub fn note(s: &str) {
    println!("  {}", tint(90, &clean(s)))
}
pub fn warn(s: &str) {
    println!("  {}  {}", tint(93, "!"), clean(s))
}
pub fn good(s: &str) {
    println!("  {}  {}", tint(92, "✓"), clean(s))
}
pub fn label(k: &str, s: &str) {
    println!("  {}  {}", tint(96, &format!("{k:<13}")), clean(s))
}
pub fn line(prompt: &str) -> Result<String> {
    check()?;
    print!("  {} {prompt} ", tint(96, "›"));
    io::stdout().flush()?;
    let input = io::stdin();
    if input.is_terminal() {
        let mut fds = [PollFd::new(input.as_fd(), PollFlags::POLLIN)];
        loop {
            check()?;
            match poll(&mut fds, 150u16) {
                Ok(0) | Err(nix::errno::Errno::EINTR) => continue,
                Ok(_) => break,
                Err(e) => return Err(e.into()),
            }
        }
    }
    let mut s = String::new();
    if input.read_line(&mut s)? == 0 {
        bail!("Input closed")
    }
    while s.ends_with(['\n', '\r']) {
        s.pop();
    }
    check()?;
    Ok(s)
}
struct Echo(Termios);
impl Drop for Echo {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), SetArg::TCSANOW, &self.0);
        println!();
    }
}
pub fn secret(prompt: &str) -> Result<Secret> {
    ensure!(
        io::stdin().is_terminal(),
        "Use a terminal for hidden input or supply a private file"
    );
    let guard = Echo(termios::tcgetattr(io::stdin())?);
    let mut hidden = guard.0.clone();
    hidden
        .local_flags
        .remove(LocalFlags::ECHO | LocalFlags::ECHONL);
    termios::tcsetattr(io::stdin(), SetArg::TCSAFLUSH, &hidden)?;
    let value = Secret::new(line(prompt)?);
    drop(guard);
    Ok(value)
}
pub fn password(p: Option<&Path>, new: bool) -> Result<Secret> {
    if let Some(path) = p {
        let pw = secret_file(&expand(path))?;
        pass(&pw, new)?;
        return Ok(pw);
    }
    if new {
        note("Use 12+ characters. Keep this passphrase for recovery.")
    }
    loop {
        let v = secret(if new {
            "New passphrase"
        } else {
            "Backup passphrase"
        })?;
        if let Err(e) = pass(&v, new) {
            warn(&e.to_string());
            continue;
        }
        if new && v != secret("Confirm passphrase")? {
            warn("Passphrases differ. Try again.");
            continue;
        }
        return Ok(v);
    }
}
pub fn choice(prompt: &str, opts: &[&str]) -> Result<String> {
    loop {
        let raw = line(prompt)?;
        let s = raw.trim();
        if opts.contains(&s) {
            return Ok(s.to_owned());
        }
        warn(&format!("Choose {}.", opts.join(", ")));
    }
}
pub fn confirm(prompt: &str, word: &str) -> Result<bool> {
    let s = choice(&format!("{prompt}  {word} or Enter to cancel"), &[word, ""])?;
    Ok(s == word)
}
pub fn yes(prompt: &str) -> Result<bool> {
    loop {
        match line(&format!("{prompt} [y/n]"))?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => warn("Enter y or n."),
        }
    }
}
pub fn path(prompt: &str) -> Result<PathBuf> {
    loop {
        let s = line(prompt)?;
        let s = s.trim().trim_matches(['"', '\'']);
        if !s.is_empty() {
            return Ok(expand(Path::new(s)));
        }
        warn("Enter a path.")
    }
}
