use crate::{
    api::{self, Api, Client},
    package::{Package, extension},
    storage::{self, code, id, items, string},
    ui,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    time::Instant,
};

pub enum Source {
    Package(Box<Package>),
    Online { api: Client, me: V },
}
pub struct Invitations {
    pub client: Client,
    pub channels: V,
}
pub fn invitation_map(p: &Path) -> Result<V> {
    let map: V = serde_json::from_slice(&storage::read_file(p, 1024 * 1024, false)?)?;
    let obj = map
        .as_object()
        .context("Expected a JSON map of server ID to bot channel ID")?;
    ensure!(
        !obj.is_empty()
            && obj
                .iter()
                .all(|(k, v)| id(&json!(k)).is_some() && id(v).is_some()),
        "Use numeric Discord IDs for the invitation map"
    );
    Ok(map)
}
fn invite(api: &mut impl Api, guild: &str, channel: &str) -> Result<String> {
    let url = format!("/channels/{channel}");
    let info = api.get(&url)?;
    ensure!(
        id(&info["id"]).as_deref() == Some(channel)
            && id(&info["guild_id"]).as_deref() == Some(guild),
        "Channel belongs to a different server"
    );
    let r = api.post(
        &format!("{url}/invites"),
        &json!({"max_age":604800,"max_uses":1,"temporary":false,"unique":true}),
    )?;
    ensure!(
        id(&r["guild"]["id"]).as_deref() == Some(guild)
            && id(&r["channel"]["id"]).as_deref() == Some(channel),
        "Unconfirmed invitation destination"
    );
    Ok(code(&r["code"])
        .context("Invalid invitation response")?
        .to_owned())
}
fn fresh(user: &V, source: &str) -> Result<V> {
    let uid = id(&user["id"]).context("Missing account ID")?;
    let name = user["username"]
        .as_str()
        .context("Missing Discord username")?;
    Ok(json!({
        "version":concat!("linux-",env!("CARGO_PKG_VERSION")),"schema_version":1,
        "created_at":Utc::now().to_rfc3339(),"status":"partial","recovery_notice":"","sections":{},"warnings":[],
        "source":source,"id":uid,"name":name,"global_name":user["global_name"].as_str(),
        "guilds":[],"users":{},"friends":[],"blocked":[],"incoming":[],"outgoing":[],
        "group-chats":[],"dm-history":[]
    }))
}
pub fn filename(dir: &Path, partial: bool) -> Result<PathBuf> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
    let stamp = Utc::now().format("%Y-%m-%d_%H-%M-%S");
    let suffix = if partial { "-partial" } else { "" };
    Ok(dir.join(format!(
        "backup-{stamp}-{:016x}{suffix}.bkup",
        u64::from_le_bytes(random)
    )))
}
fn elapsed(sec: f64) -> String {
    let n = sec.ceil().max(1.) as u64;
    if n < 60 {
        format!("{n}s")
    } else {
        format!("{}m {:02}s", n / 60, n % 60)
    }
}
struct History {
    path: PathBuf,
    values: Vec<f64>,
}
impl History {
    fn new(user: &str, mode: &str) -> Self {
        let hash = Sha256::digest(format!("{user}:{mode}"));
        let path = storage::data()
            .join("timings")
            .join(format!("{hash:x}.json"));
        let values = storage::read_file(&path, 4096, true)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<f64>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|n| (0.01..=1000.).contains(n))
            .take(5)
            .collect();
        Self { path, values }
    }
    fn estimate(&self, weight: f64) -> f64 {
        if self.values.is_empty() {
            return weight;
        }
        let mut v = self.values.clone();
        v.sort_by(f64::total_cmp);
        weight * v[v.len() / 2]
    }
    fn record(mut self, ratio: f64) {
        self.values.insert(0, ratio);
        self.values.truncate(5);
        let _ = storage::write(
            &self.path,
            &json!(self.values).to_string().into_bytes(),
            true,
        );
    }
}
struct Tracker<'a> {
    path: PathBuf,
    pw: &'a str,
    started: Instant,
    checkpoint: Option<Instant>,
    estimate: f64,
    weight: f64,
    done: f64,

    interactive: bool,
}
impl Tracker<'_> {
    fn progress(&mut self, task: &str) {
        if !self.interactive {
            return;
        }
        let spent = self.started.elapsed().as_secs_f64();
        let ratio = (self.done / self.weight).clamp(0., 0.99);
        let estimate = if ratio > 0.1 {
            0.4 * self.estimate + 0.6 * spent / ratio
        } else {
            self.estimate
        };
        let remain = elapsed((estimate - spent).max(self.estimate * (1. - ratio) * 0.4));
        print!(
            "\r\x1b[2K  {}  {:>3}%   {task:<20}  Account ETA ~{remain}",
            ui::tint(96, "◆"),
            (ratio * 100.) as u32
        );
        let _ = io::stdout().flush();
    }
    fn save(&mut self, d: &V) -> Result<()> {
        let bytes = storage::encrypt(d, self.pw)?;
        storage::write(&self.path, &bytes, self.checkpoint.is_some())?;
        self.checkpoint = Some(Instant::now());
        Ok(())
    }
    fn periodic(&mut self, d: &V) -> Result<()> {
        if self.checkpoint.is_some_and(|t| t.elapsed().as_secs() >= 5) {
            self.save(d)?
        }
        Ok(())
    }
    fn stage(
        &mut self,
        d: &mut V,
        label: &str,
        cost: f64,
        work: impl FnOnce(&mut V, &mut Self) -> Result<()>,
    ) -> Result<()> {
        if ui::cancelled() {
            return Ok(());
        }
        self.progress(label);
        let start = Instant::now();
        let result = work(d, self);
        d["performance"]["phase_seconds"][label] = json!(start.elapsed().as_secs_f64());
        self.done += cost;
        match result {
            Ok(()) => d["sections"][label] = json!("saved"),
            Err(e) => {
                d["sections"][label] = json!(if ui::cancelled() {
                    "interrupted"
                } else {
                    "partial"
                });
                d["warnings"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("{label} · {e}")));
            }
        }
        self.periodic(d)
    }
}

pub fn collect(
    source: Source,
    mut invites: Option<Invitations>,
    pw: &str,
    dir: &Path,
    bench: bool,
) -> Result<(PathBuf, bool)> {
    let (mut d, mut stages, mut weight) = match &source {
        Source::Package(p) => {
            let mut keys = vec!["Profile", "Servers", "Relationships", "Folders"];
            if p.has_channels() {
                keys.push("Contacts")
            }
            (
                fresh(&p.user, "Discord data package")?,
                keys,
                0.65 + p.work() as f64 * 0.00015,
            )
        }
        Source::Online { me, .. } => {
            let mut keys = vec!["Servers"];
            for k in ["avatar", "banner"] {
                if me[k].is_string() {
                    keys.push(k);
                }
            }
            let w = 1.0 + keys.len() as f64 * 0.65;
            (fresh(me, "Discord OAuth")?, keys, w)
        }
    };
    if let Some(i) = &invites {
        stages.push("Invitations");
        weight += i.channels.as_object().unwrap().len() as f64 * 1.1
    }
    for key in &stages {
        d["sections"][*key] = json!("pending")
    }
    storage::mark(&mut d, true);
    let history = History::new(string(&d["id"]), &stages.join("/"));
    let estimate = history.estimate(weight);
    ui::label("Account", string(&d["name"]));
    ui::label("Source", string(&d["source"]));
    ui::label(
        "Account ETA",
        &format!(
            "~{}  ·  {}",
            elapsed(estimate),
            if history.values.is_empty() {
                "first estimate"
            } else {
                "based on past runs"
            }
        ),
    );
    io::stdout().flush()?;
    let path = filename(dir, true)?;
    let mut tr = Tracker {
        path: path.clone(),
        pw,
        started: Instant::now(),
        checkpoint: None,
        estimate,
        weight,
        done: 0.,

        interactive: io::stdout().is_terminal() && std::env::var("TERM").as_deref() != Ok("dumb"),
    };
    let mut waits = 0.;
    let mut limits = 0;
    let run = || -> Result<()> {
        match source {
            Source::Package(mut p) => {
                tr.stage(&mut d, "Profile", 0.05, |d, _| p.profile(d))?;
                tr.stage(&mut d, "Servers", 0.05, |d, _| p.servers(d))?;
                tr.save(&d)?;
                tr.stage(&mut d, "Relationships", 0.2, |d, _| p.relationships(d))?;
                tr.stage(&mut d, "Folders", 0.02, |d, _| p.layout(d))?;
                if p.has_channels() {
                    tr.stage(
                        &mut d,
                        "Contacts",
                        0.05 + p.work() as f64 * 0.00015,
                        |d, t| p.contacts(d, |data| t.periodic(data)),
                    )?
                }
            }
            Source::Online { mut api, me } => {
                tr.stage(&mut d, "Servers", 0.65, |d, _| {
                    api::guilds(&mut api, d["guilds"].as_array_mut().unwrap())
                })?;
                waits += api.waited;
                limits += api.limits;
                tr.save(&d)?;
                for k in ["avatar", "banner"] {
                    if let Some(hash) = me[k].as_str() {
                        tr.stage(&mut d, k, 0.65, |d, _| {
                            let bytes = api::image(string(&d["id"]), k, hash)?;
                            ensure!(extension(&bytes).is_some(), "Invalid image");
                            d[format!("{k}-bytes")] = json!(STANDARD.encode(bytes));
                            Ok(())
                        })?
                    }
                }
            }
        }
        if let Some(i) = invites.as_mut() {
            let map = i.channels.as_object().unwrap();
            tr.stage(&mut d, "Invitations", 0., |d, t| {
                for (guild, c) in map {
                    ui::check()?;
                    let target = d["guilds"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|g| g["id"] == *guild)
                        .context(
                            "A selected server is missing from this account. Check the channel map",
                        )?;
                    let link = invite(&mut i.client, guild, &id(c).unwrap())?;
                    target["invite-code"] = json!(link);
                    t.done += 1.1;
                    t.progress("Invitations");
                    t.periodic(d)?;
                }
                Ok(())
            })?;
            waits += i.client.waited;
            limits += i.client.limits;
        }
        if ui::cancelled() {
            d["interrupted"] = json!(true);
            d["warnings"]
                .as_array_mut()
                .unwrap()
                .push(json!("Stopped early. Pending sections may be missing."));
        }
        let incomplete = ui::cancelled()
            || d["sections"]
                .as_object()
                .unwrap()
                .values()
                .any(|s| s != "saved");
        storage::mark(&mut d, incomplete);
        d["duration_seconds"] = json!(tr.started.elapsed().as_secs_f64());
        d["cooldown_seconds"] = json!(waits);
        d["performance"]["rate_limits"] = json!(limits);
        d["performance"]["estimated_seconds"] = json!(estimate);
        tr.progress("Encrypting");
        tr.save(&d)
    };
    let result = run();
    if tr.interactive {
        print!("\r\x1b[2K")
    }
    result.with_context(|| {
        if path.exists() {
            format!("Last checkpoint kept at {}", path.display())
        } else {
            "Could not save an encrypted backup".into()
        }
    })?;
    let incomplete = storage::partial(&d);
    let mut saved = path.clone();
    if !incomplete {
        let final_path = path.with_file_name(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .replace("-partial.bkup", ".bkup"),
        );
        std::fs::hard_link(&path, &final_path)
            .with_context(|| format!("Complete backup kept at {}", path.display()))?;
        std::fs::remove_file(&path)?;
        saved = final_path;
    }
    let spent = tr.started.elapsed().as_secs_f64();
    if !bench && !incomplete {
        history.record(spent / weight)
    }
    println!();
    if incomplete {
        ui::warn("Partial backup · saved entries are usable")
    } else {
        ui::good("Backup complete · encrypted")
    }
    counts(&d);
    ui::label(
        "Time",
        &format!(
            "{spent:.1}s  ·  estimated ~{}  ·  {waits:.1}s waiting",
            elapsed(estimate)
        ),
    );
    if !bench {
        ui::label("Saved", &saved.display().to_string())
    }
    warnings(&d, 3);
    Ok((saved, incomplete))
}
pub fn counts(d: &V) {
    let mut fields = vec![];
    for (k, name) in [
        ("guilds", "servers"),
        ("friends", "friends"),
        ("dm-history", "DM contacts"),
        ("group-chats", "groups"),
    ] {
        if d["source"] == "Discord OAuth" && k != "guilds" {
            continue;
        }
        if d.get(k).is_some() {
            let count = items(&d[k]).len();
            let name = if count == 1 {
                name.trim_end_matches('s')
            } else {
                name
            };
            fields.push(format!("{count} {name}"))
        }
    }
    ui::label("Contents", &fields.join("  ·  "));
}
pub fn warnings(d: &V, limit: usize) {
    let w = items(&d["warnings"]);
    for msg in w.iter().take(limit) {
        ui::warn(string(msg))
    }
    if w.len() > limit {
        ui::note(&format!(
            "{} more. Use inspect for all warnings.",
            w.len() - limit
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Mock;
    impl Api for Mock {
        fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V> {
            match path {
                "/channels/22" => Ok(json!({"id":"22","guild_id":"11"})),
                "/channels/22/invites" => {
                    assert_eq!(payload.unwrap()["max_uses"], 1);
                    Ok(json!({"guild":{"id":"11"},"channel":{"id":"22"},"code":"example"}))
                }
                _ => panic!("Unexpected request"),
            }
        }
    }
    #[test]
    fn creates_scoped_invite_only_in_selected_server() {
        assert_eq!(invite(&mut Mock, "11", "22").unwrap(), "example");
        assert!(invite(&mut Mock, "33", "22").is_err())
    }
    #[test]
    fn eta_scoped_to_account_and_mode() {
        let mut a = History::new("1", "zip");
        let b = History::new("2", "zip");
        assert_ne!(a.path, b.path);
        assert_ne!(a.path, History::new("1", "bot").path);
        a.values = vec![0.9, 1.5, 10.];
        assert_eq!(a.estimate(2.), 3.);
    }
}
