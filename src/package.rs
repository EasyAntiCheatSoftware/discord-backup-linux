//! Import only recovery fields from an official Discord data package.
//! ZIP entry names never become output paths. Message bodies are never opened.
use crate::{
    storage::{RELATIONS, code, folders, id, items, string},
    ui,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::Read,
    path::Path,
};
use zip::ZipArchive;

pub fn extension(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("gif")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

pub struct Package {
    archive: ZipArchive<File>,
    entries: BTreeMap<String, usize>,
    pub user: V,
    remaining: usize,
}

fn allowed(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    match parts.as_slice() {
        ["account", "user.json" | "account.json"] | ["servers" | "guilds", "index.json"] => true,
        ["account", f] => f.starts_with("avatar.") || f.starts_with("banner."),
        ["servers" | "guilds", _, "guild.json" | "server.json"]
        | ["messages", _, "channel.json"] => true,
        _ => false,
    }
}
impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        ensure!(file.metadata()?.is_file(), "Choose a Discord data ZIP");
        let archive = ZipArchive::new(file).context("Cannot read Discord data ZIP")?;
        ensure!(archive.len() <= 250_000, "Too many ZIP entries");
        let mut entries = BTreeMap::new();
        for (i, key) in archive.file_names().enumerate() {
            let key = key?.to_ascii_lowercase();
            if allowed(&key) {
                ensure!(entries.insert(key, i).is_none(), "Duplicate ZIP input");
            }
        }
        let mut pkg = Self {
            archive,
            entries,
            user: V::Null,
            remaining: 96 * 1024 * 1024,
        };
        let index=*pkg.entries.get("account/user.json").or_else(||pkg.entries.get("account/account.json")).context("Missing Account/user.json. Select the original Discord ZIP with account information")?;
        pkg.user = pkg.json(index)?;
        ensure!(
            id(&pkg.user["id"]).is_some() && pkg.user["username"].is_string(),
            "Missing account ID or username"
        );
        Ok(pkg)
    }
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        let file = self.archive.by_index(n)?;
        let limit = self.remaining.min(16 * 1024 * 1024);
        ensure!(
            file.size() <= limit as u64,
            "ZIP entry exceeds import limit"
        );
        let mut buf = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut buf)?;
        self.remaining = self.remaining.saturating_sub(buf.len());
        ensure!(buf.len() <= limit, "ZIP import limit reached");
        Ok(buf)
    }
    fn json(&mut self, n: usize) -> Result<V> {
        let bytes = self.bytes(n)?;
        Ok(serde_json::from_slice(
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
        )?)
    }
    pub fn work(&self) -> usize {
        self.entries.len() + items(&self.user["relationships"]).len()
    }
    pub fn profile(&mut self, d: &mut V) -> Result<()> {
        d["bio"] = json!(string(&self.user["bio"]));
        let mut invalid = false;
        for field in ["avatar", "banner"] {
            let prefix = format!("account/{field}.");
            if let Some(i) = self
                .entries
                .iter()
                .find(|(k, _)| k.starts_with(&prefix))
                .map(|(_, i)| *i)
            {
                match self.bytes(i) {
                    Ok(bytes) if extension(&bytes).is_some() => {
                        d[format!("{field}-bytes")] = json!(STANDARD.encode(bytes))
                    }
                    _ => invalid = true,
                }
            }
        }
        ensure!(!invalid, "An image was unreadable or unsupported");
        Ok(())
    }
    pub fn layout(&self, d: &mut V) -> Result<()> {
        let f = self.user["settings"]
            .get("guild_folders")
            .or_else(|| self.user.get("guild_folders"));
        if let Some(f) = f.filter(|f| !f.is_null()) {
            ensure!(folders(f), "Folder layout was not recognized");
            d["guild_folders"]=V::Array(items(f).iter().map(|x|json!({"guild_ids":x["guild_ids"],"id":x["id"],"name":x["name"],"color":x["color"]})).collect());
        } else {
            d["guild_folders"] = V::Null
        }
        Ok(())
    }
    pub fn relationships(&self, d: &mut V) -> Result<()> {
        let mut missing = 0;
        for r in self.user["relationships"]
            .as_array()
            .context("No relationship list in this package")?
        {
            ui::check()?;
            let Some(uid) = id(&r["id"]).or_else(|| id(&r["user"]["id"])) else {
                missing += 1;
                continue;
            };
            let key = match r["type"].as_u64() {
                Some(1..=4) => RELATIONS[r["type"].as_u64().unwrap() as usize - 1],
                _ => {
                    missing += 1;
                    continue;
                }
            };
            d[key].as_array_mut().unwrap().push(json!(uid));
            let u = &r["user"];
            if let Some(name) = u["username"].as_str().or_else(|| r["username"].as_str()) {
                d["users"][&uid] =
                    json!({"username":name,"id":uid,"discriminator":string(&u["discriminator"])});
            }
        }
        ensure!(missing == 0, "{missing} unrecognized relationship entries");
        Ok(())
    }
    pub fn servers(&mut self, d: &mut V) -> Result<()> {
        let entries = self
            .entries
            .iter()
            .filter(|(k, _)| k.starts_with("servers/") || k.starts_with("guilds/"))
            .map(|(k, i)| (k.clone(), *i))
            .collect::<Vec<_>>();
        ensure!(
            !entries.is_empty(),
            "No server data. Include Servers when requesting your package"
        );
        let mut invalid = 0;
        let mut idx = BTreeMap::new();
        let out = d["guilds"].as_array_mut().unwrap();
        for (key, n) in entries {
            ui::check()?;
            let Ok(v) = self.json(n) else {
                invalid += 1;
                continue;
            };
            if key.ends_with("/index.json") {
                if let Some(obj) = v.as_object() {
                    for (uid, name) in obj {
                        if id(&json!(uid)).is_none() || !name.is_string() {
                            invalid += 1;
                            continue;
                        }
                        if !idx.contains_key(uid) {
                            idx.insert(uid.clone(), out.len());
                            out.push(json!({"id":uid,"name":name}));
                        }
                    }
                } else {
                    invalid += 1
                }
            } else if let Some(uid) = id(&v["id"]).or_else(|| id(&json!(key.split('/').nth(1)))) {
                let pos = *idx.entry(uid.clone()).or_insert_with(|| {
                    out.push(json!({"id":uid,"name":"Unknown"}));
                    out.len() - 1
                });
                if v["name"].is_string() {
                    out[pos]["name"] = v["name"].clone()
                }
                if let Some(vanity) = code(&v["vanity_url_code"]) {
                    out[pos]["invite-code"] = json!(vanity);
                }
            } else {
                invalid += 1
            }
        }
        ensure!(invalid == 0, "{invalid} server entries could not be read");
        Ok(())
    }
    pub fn contacts(&mut self, d: &mut V, mut tick: impl FnMut(&V) -> Result<()>) -> Result<()> {
        let entries = self
            .entries
            .iter()
            .filter(|(k, _)| k.starts_with("messages/"))
            .map(|(_, i)| *i)
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        let mut invalid = 0;
        for (i, n) in entries.into_iter().enumerate() {
            ui::check()?;
            if i % 100 == 0 {
                tick(d)?;
            }
            let Ok(c) = self.json(n) else {
                invalid += 1;
                continue;
            };
            let kind = string(&c["type"]).to_ascii_lowercase();
            let dm = c["type"] == 1
                || matches!(kind.as_str(), "dm" | "direct_message" | "direct message");
            let group =
                c["type"] == 3 || matches!(kind.as_str(), "group_dm" | "group dm" | "group");
            if !dm && !group {
                if c["type"].is_null() || c["recipients"].is_array() {
                    invalid += 1
                }
                continue;
            }
            let ids = items(&c["recipients"])
                .iter()
                .filter_map(|u| id(u).or_else(|| id(&u["id"])))
                .filter(|uid| Some(uid) != id(&d["id"]).as_ref())
                .collect::<Vec<_>>();
            if group {
                let Some(uid) = id(&c["id"]) else {
                    invalid += 1;
                    continue;
                };
                d["group-chats"].as_array_mut().unwrap().push(
                    json!({"id":uid,"name":c["name"].as_str().unwrap_or("Group"),"recipients":ids}),
                );
            } else if ids.is_empty() {
                invalid += 1
            } else {
                for uid in ids {
                    if seen.insert(uid.clone()) {
                        let name = d["users"][&uid]["username"]
                            .as_str()
                            .unwrap_or(&uid)
                            .to_owned();
                        d["dm-history"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"user_id":uid,"user":name}));
                    }
                }
            }
        }
        ensure!(invalid == 0, "{invalid} channel records could not be read");
        Ok(())
    }
    pub fn has_channels(&self) -> bool {
        self.entries.keys().any(|k| k.starts_with("messages/"))
    }
}
