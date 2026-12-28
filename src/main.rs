#![forbid(unsafe_code)]
mod api;
mod backup;
mod hub;
mod install;
mod oauth;
mod package;
mod recovery;
mod storage;
mod ui;

use anyhow::{Result, ensure};
use api::Api;
use backup::{Invitations, Source};
use clap::{Args, Parser, Subcommand};
use std::path::{Path, PathBuf};
use storage::{backups, config, expand, partial};
use ui::{Color, choice, password, path};

#[derive(Parser)]
#[command(
    name = "discord-backup",
    version,
    about = "Encrypted Discord account backups and guided recovery on Linux"
)]
struct Cli {
    #[arg(long, global = true, value_enum, default_value = "auto")]
    color: Color,
    #[arg(
        long,
        global = true,
        help = "Owner-only passphrase file for unattended use"
    )]
    passphrase_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}
#[derive(Subcommand)]
enum Cmd {
    /// Import a Discord ZIP or sign in with a browser or OAuth2 access token
    Backup(Options),
    /// Time a backup in temporary storage
    SpeedTest(Options),
    /// Browse backups or open a file
    Recover { path: Option<PathBuf> },
    /// Show all section states and warnings offline
    Inspect { file: PathBuf },
    /// Extract a private offline page and saved files
    Export {
        file: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Encrypt a separate copy of a legacy JSON file
    Encrypt {
        file: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Set up a private Discord bot recovery hub
    Hub { file: PathBuf },
    /// Save a renewable OAuth grant for scheduled backups
    Authorize {
        #[arg(long)]
        client_id: String,
        #[arg(long)]
        session_file: Option<PathBuf>,
    },
    /// Create an owner-only passphrase file for scheduling
    SavePassphrase {
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Write daily systemd user units without enabling them
    Schedule {
        #[arg(long)]
        session_file: Option<PathBuf>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Add this executable to the desktop applications menu
    InstallDesktop,
}
#[derive(Args, Default)]
struct Options {
    /// Original Discord data package ZIP, processed offline
    #[arg(long,conflicts_with_all=["client_id","session_file","invite_channels"])]
    package: Option<PathBuf>,
    /// Discord application ID for browser sign-in
    #[arg(long, conflicts_with = "session_file")]
    client_id: Option<String>,
    /// Private session saved with authorize
    #[arg(long)]
    session_file: Option<PathBuf>,
    /// Prompt privately for a Discord OAuth2 access token (identify and guilds)
    #[arg(long, conflicts_with_all = ["package", "client_id", "session_file"])]
    prompt_token: bool,
    /// Backup directory
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Optional JSON map of server IDs to channels for bot-created invites
    #[arg(long, conflicts_with = "no_invites")]
    invite_channels: Option<PathBuf>,
    #[arg(long, hide = true)]
    no_invites: bool,
}
fn directory(p: Option<PathBuf>) -> PathBuf {
    p.map(|s| expand(&s)).unwrap_or_else(backups)
}
fn session(p: Option<PathBuf>) -> PathBuf {
    p.map(|s| expand(&s))
        .unwrap_or_else(|| config().join("oauth.json"))
}
fn run_backup(mut opts: Options, pw: Option<&Path>, bench: bool) -> Result<(PathBuf, bool)> {
    if opts.package.is_none()
        && opts.session_file.is_none()
        && opts.client_id.is_none()
        && opts.invite_channels.is_none()
        && !opts.prompt_token
    {
        ui::menu(&[
            ("1", "Import a Discord data ZIP"),
            ("2", "Sign in with Discord"),
            ("3", "Enter a Discord OAuth2 access token"),
        ]);
        match choice("Source", &["1", "2", "3"])?.as_str() {
            "1" => opts.package = Some(path("Discord ZIP")?),
            "3" => opts.prompt_token = true,
            _ => {}
        }
    }
    let source = if let Some(p) = opts.package {
        Source::Package(Box::new(package::Package::open(&expand(&p))?))
    } else {
        ui::note("Online backups save your server list and available profile images.");
        let (api, me) = if opts.prompt_token {
            oauth::prompt_login()?
        } else {
            let session = opts.session_file.as_deref().map(expand);
            let mut api = oauth::login(opts.client_id.as_deref(), session.as_deref(), None)?;
            let me = api.get("/users/@me")?;
            (api, me)
        };
        Source::Online { api, me }
    };
    let invites = if let Some(p) = opts.invite_channels {
        ensure!(!bench, "Speed tests never create invitations");
        let channels = backup::invitation_map(&expand(&p))?;
        let (client, _) = hub::bot()?;
        for (guild, c) in channels.as_object().unwrap() {
            ui::label(guild, &storage::id(c).unwrap())
        }
        ensure!(
            ui::confirm(
                "Create one-use, seven-day invites in these bot channels?",
                "CREATE"
            )?,
            "Invitation creation cancelled"
        );
        Some(Invitations { client, channels })
    } else {
        None
    };
    if bench {
        let scratch = tempfile::tempdir()?;
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
        let key = storage::Secret::new(format!("{bytes:x?}"));
        let result = backup::collect(source, None, &key, scratch.path(), true);
        scratch.close()?;
        result
    } else {
        let key = password(pw, true)?;
        backup::collect(source, invites, &key, &directory(opts.output), false)
    }
}
fn load(p: &Path, pw: Option<&Path>) -> Result<serde_json::Value> {
    storage::load(&expand(p), || password(pw, false))
}
fn recover(at: Option<PathBuf>, last: Option<&Path>, pw: Option<&Path>) -> Result<()> {
    let Some(p) = recovery::pick(at.as_deref().map(expand), last)? else {
        return Ok(());
    };
    let d = load(&p, pw)?;
    recovery::summary(&d, false);
    loop {
        println!();
        ui::menu(&[
            ("1", "Export recovery page and files"),
            ("2", "Create private bot hub"),
            ("3", "Show details and warnings"),
            ("0", "Back"),
        ]);
        let result = match choice("Recover", &["1", "2", "3", "0"])?.as_str() {
            "1" => recovery::export(&d, &path("New private folder")?).map(|_| ()),
            "2" => hub::run(&d),
            "3" => {
                recovery::summary(&d, true);
                Ok(())
            }
            _ => return Ok(()),
        };
        if let Err(e) = result {
            ui::warn(&format!("{e:#}"))
        }
    }
}
fn interactive(pw: Option<&Path>) -> Result<()> {
    let mut last = None;
    loop {
        ui::brand();
        ui::menu(&[
            ("1", "Back up account"),
            ("2", "Recover a backup"),
            ("0", "Exit"),
        ]);
        let action = match choice("Choose", &["0", "1", "2"])?.as_str() {
            "1" => run_backup(Options::default(), pw, false)
                .map(|(p, _)| last = p.parent().map(Path::to_owned)),
            "2" => recover(None, last.as_deref(), pw),
            _ => return Ok(()),
        };
        if let Err(e) = action {
            ui::check()?;
            ui::warn(&format!("{e:#}"))
        }
    }
}
fn run() -> Result<bool> {
    let cli = Cli::try_parse().unwrap_or_else(|error| {
        // clap normally includes the offending argument in its error output.
        // A user might have pasted a token after the prompt flag by mistake.
        if error.use_stderr() && std::env::args_os().any(|arg| {
            arg == "--prompt-token" || arg.as_encoded_bytes().starts_with(b"--prompt-token=")
        }) {
            eprintln!("Invalid options. Use backup --prompt-token alone and paste the token at the hidden prompt.");
            std::process::exit(2);
        }
        error.exit()
    });
    ui::init(cli.color)?;
    let pw = cli.passphrase_file.as_deref();
    match cli.command {
        None => interactive(pw)?,
        Some(Cmd::Backup(opts)) => return Ok(run_backup(opts, pw, false)?.1),
        Some(Cmd::SpeedTest(opts)) => return Ok(run_backup(opts, pw, true)?.1),
        Some(Cmd::Recover { path }) => recover(path, None, pw)?,
        Some(Cmd::Inspect { file }) => recovery::summary(&load(&file, pw)?, true),
        Some(Cmd::Export { file, output }) => {
            return recovery::export(&load(&file, pw)?, &expand(&output));
        }
        Some(Cmd::Hub { file }) => hub::run(&load(&file, pw)?)?,
        Some(Cmd::Encrypt { file, output }) => {
            let d = storage::load(&expand(&file), || anyhow::bail!("Already encrypted"))?;
            let dir = directory(output);
            let p = backup::filename(&dir, partial(&d))?;
            storage::write(&p, &storage::encrypt(&d, &password(pw, true)?)?, false)?;
            ui::label("Saved", &p.display().to_string());
            ui::note("The original file is still plaintext.");
        }
        Some(Cmd::Authorize {
            client_id,
            session_file,
        }) => {
            let p = session(session_file);
            ensure!(!p.exists(), "Choose an unused session file");
            ui::warn("This saves a refresh token on disk. Keep it private.");
            oauth::login(Some(&client_id), None, Some(&p))?;
            ui::label("Saved", &p.display().to_string());
        }
        Some(Cmd::SavePassphrase { output }) => {
            let p = output
                .as_deref()
                .map(expand)
                .unwrap_or_else(|| config().join("backup-passphrase"));
            ui::warn("This saves your passphrase in plaintext. Keep the file private.");
            storage::write(&p, password(None, true)?.as_bytes(), false)?;
            ui::label("Saved", &p.display().to_string());
        }
        Some(Cmd::Schedule {
            session_file,
            output,
        }) => install::schedule(
            &session(session_file),
            &pw.map(expand)
                .unwrap_or_else(|| config().join("backup-passphrase")),
            &directory(output),
        )?,
        Some(Cmd::InstallDesktop) => install::desktop()?,
    }
    Ok(false)
}
fn main() {
    let result = run();
    let code = if ui::cancelled() {
        130
    } else {
        match result {
            Ok(false) => 0,
            Ok(true) => 2,
            Err(e) => {
                eprintln!("Error · {}", ui::clean(&format!("{e:#}")));
                1
            }
        }
    };
    std::process::exit(code)
}
