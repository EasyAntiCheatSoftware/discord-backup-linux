use crate::{
    api::{Api, Client, guilds},
    recovery,
    storage::{RELATIONS, code, id, items, string},
    ui,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use std::collections::{HashMap, HashSet};

type Plan = Vec<(&'static str, Vec<String>)>;
fn safe(s: &str) -> String {
    let mut out = String::new();
    for c in ui::clean(s).chars().take(180) {
        if "\\*_~|[]<>\u{60}".contains(c) {
            out.push('\\')
        }
        out.push(c);
        if matches!(c, '@' | '.' | ':') {
            out.push('\u{200b}')
        }
    }
    out
}
fn entry(g: &V) -> String {
    let invite = code(&g["invite-code"])
        .map(|s| format!("https://discord.gg/{s}"))
        .unwrap_or("No invite saved".into());
    format!(
        "{} ({}) · {invite}",
        safe(string(&g["name"])),
        id(&g["id"]).unwrap_or_default()
    )
}
fn chunks(lines: Vec<String>) -> Result<Vec<String>> {
    let mut messages = vec![];
    let mut buf = String::new();
    for line in lines {
        let size = line.encode_utf16().count() + 1;
        ensure!(size <= 1900, "Entry too long. Use offline export");
        if buf.encode_utf16().count() + size > 1900 {
            messages.push(std::mem::take(&mut buf))
        }
        buf.push_str(&line);
        buf.push('\n');
        ensure!(
            messages.len() < 250,
            "Too many messages. Use offline export"
        );
    }
    if !buf.is_empty() {
        messages.push(buf)
    }
    Ok(messages)
}
fn plan(d: &V, contacts: bool) -> Result<Plan> {
    let mut plan = vec![(
        "read-me",
        vec![format!(
            "Recovery for {} ({}) · {}\nFollow saved invites and add contacts manually. Use the offline export for profile files. Administrators can read these channels.",
            safe(string(&d["name"])),
            id(&d["id"]).unwrap(),
            safe(d["status"].as_str().unwrap_or("Legacy"))
        )],
    )];
    let mut add = |name, lines: Vec<String>| -> Result<()> {
        if !lines.is_empty() {
            plan.push((name, chunks(lines)?))
        }
        Ok(())
    };
    let servers: HashMap<_, _> = items(&d["guilds"])
        .iter()
        .filter_map(|g| Some((id(&g["id"])?, g)))
        .collect();
    let mut seen = HashSet::new();
    let mut lines = vec![];
    for folder in items(&d["guild_folders"]) {
        lines.push(format!(
            "Folder · {}",
            safe(folder["name"].as_str().unwrap_or("Unfoldered"))
        ));
        for uid in items(&folder["guild_ids"]).iter().filter_map(id) {
            if seen.insert(uid.clone()) {
                lines.push(servers.get(&uid).map(|g| entry(g)).unwrap_or(uid))
            }
        }
    }
    for g in items(&d["guilds"]) {
        if id(&g["id"]).is_none_or(|uid| seen.insert(uid)) {
            lines.push(entry(g))
        }
    }
    add("servers", lines)?;
    add(
        "group-chats",
        items(&d["group-chats"]).iter().map(entry).collect(),
    )?;
    if contacts {
        let mut lines = vec![];
        for k in RELATIONS {
            for uid in items(&d[k]).iter().filter_map(id) {
                lines.push(format!(
                    "{k} · {} · https://discord.com/users/{uid}",
                    safe(&recovery::label(d, &uid))
                ))
            }
        }
        add("relationships", lines)?;
        add(
            "dm-contacts",
            items(&d["dm-history"])
                .iter()
                .filter_map(|c| {
                    let uid = id(&c["user_id"])?;
                    Some(format!(
                        "{} · https://discord.com/users/{uid}",
                        safe(string(&c["user"]))
                    ))
                })
                .collect(),
        )?;
    }
    add(
        "backup-warnings",
        items(&d["warnings"])
            .iter()
            .map(|s| safe(string(s)))
            .collect(),
    )?;
    ensure!(
        plan.iter().map(|(_, m)| m.len()).sum::<usize>() <= 250,
        "Hub exceeds 250 messages. Use offline export"
    );
    Ok(plan)
}

#[derive(PartialEq)]
struct Destination {
    server: String,
    owner: String,
    bot: String,
    name: String,
}
impl Destination {
    fn fetch(api: &mut impl Api, server: &str, bot: &str) -> Result<Self> {
        let g = api.get(&format!("/guilds/{server}"))?;
        ensure!(
            id(&g["id"]).as_deref() == Some(server),
            "Wrong recovery server"
        );
        Ok(Self {
            server: server.into(),
            owner: id(&g["owner_id"]).context("Cannot verify owner")?,
            bot: bot.into(),
            name: g["name"].as_str().context("Missing server name")?.into(),
        })
    }
    fn permissions(&self) -> V {
        json!([
            {"id":self.server,"type":0,"allow":"0","deny":"1024"},
            {"id":self.owner,"type":1,"allow":"68608","deny":"0"},
            {"id":self.bot,"type":1,"allow":"68608","deny":"0"}
        ])
    }
    fn verify(&self, c: &V, uid: &str, parent: Option<&str>) -> Result<()> {
        let expected = self.permissions();
        let perms = items(&c["permission_overwrites"]);
        ensure!(
            id(&c["id"]).as_deref() == Some(uid)
                && id(&c["guild_id"]).as_deref() == Some(&self.server)
                && c["type"] == if parent.is_some() { 0 } else { 4 }
                && c["parent_id"].as_str() == parent
                && perms.len() == 3
                && items(&expected).iter().all(|e| perms.iter().any(|a| [
                    "id", "type", "allow", "deny"
                ]
                .iter()
                .all(|k| a[*k] == e[*k]))),
            "Cannot verify private permissions. Publishing stopped"
        );
        Ok(())
    }
    fn create(&self, api: &mut impl Api, name: &str, parent: Option<&str>) -> Result<String> {
        let mut payload = json!({"name":name,"type":if parent.is_some(){0}else{4},"permission_overwrites":self.permissions()});
        if let Some(p) = parent {
            payload["parent_id"] = json!(p)
        }
        let r = api.post(&format!("/guilds/{}/channels", self.server), &payload)?;
        let uid = id(&r["id"]).context("Unconfirmed channel creation")?;
        self.verify(&api.get(&format!("/channels/{uid}"))?, &uid, parent)?;
        Ok(uid)
    }
    fn publish(&self, api: &mut impl Api, plan: Plan, sent: &mut usize) -> Result<()> {
        ensure!(
            &Self::fetch(api, &self.server, &self.bot)? == self,
            "Destination changed. Preview again"
        );
        let parent = self.create(api, "Account recovery", None)?;
        ui::label(
            "Category",
            &format!("https://discord.com/channels/{}/{parent}", self.server),
        );
        for (name, messages) in plan {
            let channel = self.create(api, name, Some(&parent))?;
            for msg in messages {
                let path = format!("/channels/{channel}");
                self.verify(&api.get(&path)?, &channel, Some(&parent))?;
                let r = api.post(
                    &format!("{path}/messages"),
                    &json!({"content":msg,"flags":4,"allowed_mentions":{"parse":[]}}),
                )?;
                ensure!(
                    id(&r["id"]).is_some() && r["channel_id"] == channel,
                    "Delivery not confirmed"
                );
                *sent += 1;
            }
            ui::good(&format!("#{name}"))
        }
        Ok(())
    }
}
pub fn bot() -> Result<(Client, String)> {
    let mut client = Client::new(&ui::secret("Your Discord bot token")?, true)?;
    let me = client.get("/users/@me")?;
    ensure!(me["bot"] == true, "Expected a bot account");
    Ok((client, id(&me["id"]).context("Invalid bot identity")?))
}
pub fn run(d: &V) -> Result<()> {
    let (mut client, bot) = bot()?;
    let mut list = vec![];
    guilds(&mut client, &mut list)?;
    if list.is_empty() {
        ui::note(&format!(
            "Install your bot first · https://discord.com/oauth2/authorize?client_id={bot}&scope=bot&permissions=68624"
        ));
        return Ok(());
    }
    for (i, g) in list.iter().enumerate() {
        ui::label(&(i + 1).to_string(), string(&g["name"]))
    }
    let server = loop {
        let s = ui::line("Private server number or ID")?;
        let pos = s
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| list.get(i));
        if let Some(g) = pos.or_else(|| list.iter().find(|g| g["id"] == s.trim())) {
            break id(&g["id"]).unwrap();
        }
        ui::warn("Select a server from this list.")
    };
    let dest = Destination::fetch(&mut client, &server, &bot)?;
    let plan = plan(d, ui::yes("Include relationships and DM contacts?")?)?;
    ui::label("Destination", &format!("{} ({server})", dest.name));
    for (name, messages) in &plan {
        ui::label(name, &format!("{} messages", messages.len()))
    }
    ui::warn("The owner and administrators can read these private channels.");
    if ui::confirm("Create and publish?", "PUBLISH")? {
        let mut sent = 0;
        dest.publish(&mut client, plan, &mut sent)
            .with_context(|| {
                format!("Stopped after {sent} confirmed messages. Check the server before retrying")
            })?;
        ui::good("Recovery hub ready")
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn destination() -> Destination {
        Destination {
            server: "11".into(),
            owner: "22".into(),
            bot: "33".into(),
            name: "Private".into(),
        }
    }
    #[derive(Default)]
    struct Mock {
        channel: V,
        reads: usize,
        tamper: bool,
        posts: usize,
    }
    impl Api for Mock {
        fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V> {
            match (path, payload) {
                ("/guilds/11", None) => Ok(json!({"id":"11","owner_id":"22","name":"Private"})),
                ("/guilds/11/channels", Some(p)) => {
                    let mut c = p.clone();
                    c["id"] = json!(if p["type"] == 4 { "44" } else { "55" });
                    c["guild_id"] = json!("11");
                    self.channel = c.clone();
                    Ok(c)
                }
                ("/channels/44" | "/channels/55", None) => {
                    self.reads += 1;
                    if self.tamper && self.reads == 3 {
                        self.channel["permission_overwrites"][0]["deny"] = json!("0")
                    }
                    Ok(self.channel.clone())
                }
                ("/channels/55/messages", Some(p)) => {
                    assert_eq!(p["allowed_mentions"]["parse"], json!([]));
                    assert_eq!(p["flags"], 4);
                    self.posts += 1;
                    Ok(json!({"channel_id":"55","id":"66"}))
                }
                _ => panic!("Unexpected route {path}"),
            }
        }
    }
    #[test]
    fn publishes_only_after_readback() {
        let mut mock = Mock::default();
        let mut count = 0;
        destination()
            .publish(
                &mut mock,
                vec![("test", vec!["safe".into(), "more".into()])],
                &mut count,
            )
            .unwrap();
        assert_eq!((mock.reads, mock.posts, count), (4, 2, 2))
    }
    #[test]
    fn refuses_changed_permissions_before_post() {
        let mut mock = Mock {
            tamper: true,
            ..Mock::default()
        };
        let mut count = 0;
        assert!(
            destination()
                .publish(&mut mock, vec![("test", vec!["a".into()])], &mut count)
                .is_err()
        );
        assert_eq!(mock.posts, 0)
    }
    #[test]
    fn refuses_server_change() {
        let mut d = destination();
        d.name = "changed".into();
        let mut mock = Mock::default();
        assert!(d.publish(&mut mock, vec![], &mut 0).is_err());
        assert!(mock.channel.is_null())
    }
    #[test]
    fn optional_contacts_and_escaped_links() {
        let d = json!({"name":"@everyone","id":"123","friends":["45"],"guilds":[{"id":"456","name":"https://bad.example","invite-code":"invalid/../path"}]});
        let p = plan(&d, false).unwrap();
        let s = format!("{p:?}");
        assert!(
            !s.contains("@everyone")
                && !s.contains("discord.gg/")
                && !s.contains("https://bad")
                && !s.contains("users/45")
        );
        assert!(format!("{:?}", plan(&d, true).unwrap()).contains("users/45"))
    }
    #[test]
    fn bounds_utf16_messages() {
        assert_eq!(
            chunks(vec!["🙂".repeat(900), "🙂".repeat(100)])
                .unwrap()
                .len(),
            2
        );
        assert!(chunks(vec!["🙂".repeat(1000)]).is_err());
        assert!(chunks(vec!["x".repeat(1890); 251]).is_err())
    }
}
