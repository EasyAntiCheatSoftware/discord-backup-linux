use crate::{
    storage::{self, config, xdg},
    ui,
};
use anyhow::{Context, Result, ensure};
use std::path::Path;

fn quote(p: &Path) -> Result<String> {
    let s = p.to_str().context("Use UTF-8 paths")?;
    ensure!(
        p.is_absolute()
            && !s
                .chars()
                .any(|c| c.is_control() || "\"\\$\u{60}".contains(c)),
        "Choose an absolute path without quotes, backslashes, dollar signs or backticks"
    );
    let s = s.replace('%', "%%");
    Ok(format!("\"{s}\""))
}
pub fn desktop() -> Result<()> {
    let dir = xdg("XDG_DATA_HOME", ".local/share").join("applications");
    let p = dir.join("discord-backup.desktop");
    let entry = include_str!("../packaging/discord-backup.desktop").replace(
        "Exec=discord-backup",
        &format!("Exec={}", quote(&std::env::current_exe()?)?),
    );
    storage::write(&p, entry.as_bytes(), true)?;
    ui::good(&format!("Shortcut installed · {}", p.display()));
    Ok(())
}
pub fn schedule(session: &Path, password: &Path, output: &Path) -> Result<()> {
    storage::read_file(session, 65536, true)?;
    storage::pass(&storage::secret_file(password)?, true)?;
    let dir = config().parent().unwrap().join("systemd/user");
    let service = dir.join("discord-backup.service");
    let timer = dir.join("discord-backup.timer");
    ensure!(
        !service.exists() && !timer.exists(),
        "A backup unit already exists. Review it before replacing it"
    );
    let exe = quote(&std::env::current_exe()?)?;
    let session = quote(&std::path::absolute(session)?)?;
    let password = quote(&std::path::absolute(password)?)?;
    let output = quote(&std::path::absolute(output)?)?;
    let unit = format!(
        "[Unit]\nDescription=Encrypted Discord account backup\n\n[Service]\nType=oneshot\nUMask=0077\nNoNewPrivileges=yes\nStandardOutput=null\nExecStart={exe} backup --session-file {session} --passphrase-file {password} --output {output}\n"
    );
    storage::write(&service, unit.as_bytes(), false)?;
    storage::write(&timer,b"[Unit]\nDescription=Daily Discord backup\n\n[Timer]\nOnCalendar=daily\nPersistent=true\nRandomizedDelaySec=15min\n\n[Install]\nWantedBy=timers.target\n",false)?;
    ui::good(&format!("Units written in {}", dir.display()));
    ui::note("Review them before enabling with systemctl --user enable --now discord-backup.timer");
    Ok(())
}
