use crate::{
    backup,
    package::extension,
    storage::{self, RELATIONS, code, expand, id, items, partial, string},
    ui,
};
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, DirBuilder},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

pub fn recent(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = vec![];
    let mut seen = HashSet::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|f| f.is_file())
                || !entry
                    .path()
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("bkup"))
            {
                continue;
            }
            if let Ok(p) = entry.path().canonicalize()
                && seen.insert(p.clone())
            {
                files.push((entry.metadata().and_then(|m| m.modified()).ok(), p))
            }
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, p)| p).collect()
}
pub fn pick(mut at: Option<PathBuf>, last: Option<&Path>) -> Result<Option<PathBuf>> {
    let mut defaults = vec![
        PathBuf::from("."),
        PathBuf::from("backups"),
        storage::backups(),
    ];
    if let Some(dir) = last {
        defaults.push(dir.to_owned())
    }
    loop {
        if let Some(p) = &at {
            if p.is_file() {
                return Ok(at);
            }
            if !p.is_dir() {
                ui::warn("File or folder not found.");
                at = None
            }
        }
        let paths = recent(at.as_ref().map(std::slice::from_ref).unwrap_or(&defaults));
        println!();
        if paths.is_empty() {
            ui::note("No backups here. Enter another folder or a backup path.")
        }
        for (i, p) in paths.iter().take(12).enumerate() {
            let name = p.file_name().unwrap().to_string_lossy();
            let marker = if name.ends_with("-partial.bkup") {
                ui::tint(93, "  PARTIAL")
            } else {
                String::new()
            };
            println!(
                "  {}   {}{marker}",
                ui::tint(94, &format!("{:>2}", i + 1)),
                ui::clean(&name)
            );
        }
        let s = ui::line("Number, file or folder  ·  Enter newest  ·  D defaults  ·  0 back")?;
        let s = s.trim().trim_matches(['"', '\'']);
        match s {
            "0" => return Ok(None),
            "d" | "D" => at = None,
            "" if !paths.is_empty() => return Ok(paths.first().cloned()),
            "" => continue,
            _ => {
                if let Ok(n) = s.parse::<usize>() {
                    if (1..=paths.len().min(12)).contains(&n) {
                        return Ok(Some(paths[n - 1].clone()));
                    }
                    ui::warn("Choose a listed backup number.")
                } else {
                    at = Some(expand(Path::new(s)))
                }
            }
        }
    }
}
pub fn summary(d: &V, full: bool) {
    if partial(d) {
        ui::warn("PARTIAL BACKUP · saved entries are usable")
    }
    ui::label(
        "Account",
        &format!("{}  ·  {}", string(&d["name"]), id(&d["id"]).unwrap()),
    );
    ui::label("Status", d["status"].as_str().unwrap_or("Legacy · unknown"));
    if let Some(src) = d["source"].as_str() {
        ui::label("Source", src)
    }
    if let Some(date) = d["created_at"].as_str() {
        ui::label("Created", date)
    }
    backup::counts(d);
    if let Some(s) = d["sections"].as_object() {
        for (section, v) in s {
            if full || v != "saved" {
                ui::label(&ui::clean(section), string(v))
            }
        }
    }
    if full && let Some(perf) = d.get("performance") {
        ui::label("Performance", &perf.to_string())
    }
    backup::warnings(d, if full { usize::MAX } else { 3 });
}
pub fn label(d: &V, uid: &str) -> String {
    let u = &d["users"][uid];
    let name = u["username"]
        .as_str()
        .or_else(|| u["global_name"].as_str())
        .unwrap_or(uid);
    match string(&u["discriminator"]) {
        "" | "0" => name.to_string(),
        tag => format!("{name}#{tag}"),
    }
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn link(url: &str, label: &str) -> String {
    format!(
        "<a href=\"{}\" rel=\"noreferrer\">{}</a>",
        esc(url),
        esc(label)
    )
}
fn row(html: &mut String, label: &str, value: &str) {
    html.push_str(&format!(
        "<div><span>{}</span><span>{value}</span></div>\n",
        esc(label)
    ))
}
pub fn export(d: &V, dir: &Path) -> Result<bool> {
    let parent = dir.parent().context("Choose a new folder")?;
    storage::mkdir(parent)?;
    DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .context("Choose a new recovery directory. Existing folders are never overwritten")?;
    let save = |name: &str, b: &[u8]| storage::write(&dir.join(name), b, false);
    let mut html = include_str!("recovery.html").to_string();
    let mut notices = Vec::new();
    html.push_str(&format!(
        "<h1>{}</h1><p>{} · {} · {}</p>",
        esc(string(&d["name"])),
        id(&d["id"]).unwrap(),
        esc(d["created_at"].as_str().unwrap_or("Legacy backup")),
        esc(d["status"].as_str().unwrap_or("unknown status"))
    ));
    if partial(d) {
        html.push_str("<aside><strong>PARTIAL BACKUP</strong> · Saved entries are usable. See missing sections below.</aside>")
    }
    if let Some(src) = d["source"].as_str() {
        html.push_str(&format!("<p>Source · {}</p>", esc(src)))
    }
    if let Some(sections) = d["sections"].as_object() {
        for (k, v) in sections {
            row(&mut html, k, &esc(string(v)))
        }
    }
    html.push_str("<h2>Profile</h2>");
    if let Some(bio) = d["bio"].as_str() {
        save("bio.txt", bio.as_bytes())?;
        html.push_str(&format!(
            "<pre>{}</pre>{}",
            esc(bio),
            link("bio.txt", "Bio text")
        ));
    }
    for field in ["avatar", "banner"] {
        let b = string(&d[format!("{field}-bytes")]);
        if b.is_empty() {
            continue;
        }
        if let Ok(bytes) = STANDARD.decode(b)
            && let Some(ext) = extension(&bytes)
        {
            let name = format!("{field}.{ext}");
            save(&name, &bytes)?;
            html.push_str(&format!(
                "<p><a href=\"{name}\"><img src=\"{name}\" alt=\"{field}\"></a></p>"
            ));
        } else {
            notices.push(format!("Invalid {field} image. No file exported."))
        }
    }
    let mut names = HashMap::new();
    for (key, title, prefix) in [
        ("guilds", "Servers", ""),
        ("group-chats", "Group chats", "@me/"),
    ] {
        html.push_str(&format!("<h2>{title}</h2>"));
        for g in items(&d[key]) {
            let mut action = code(&g["invite-code"])
                .map(|c| link(&format!("https://discord.gg/{c}"), "Join via invite"))
                .unwrap_or("No invite saved".into());
            let name = g["name"].as_str().unwrap_or("Unknown");
            if let Some(uid) = id(&g["id"]) {
                action.push_str(&format!(
                    " · {}",
                    link(&format!("https://discord.com/channels/{prefix}{uid}"), &uid)
                ));
                if key == "guilds" {
                    names.insert(uid, name);
                }
            }
            row(&mut html, name, &action);
        }
    }
    for (key, title) in RELATIONS.into_iter().zip([
        "Friends",
        "Blocked",
        "Incoming requests",
        "Outgoing requests",
    ]) {
        if items(&d[key]).is_empty() {
            continue;
        }
        html.push_str(&format!("<h2>{title}</h2>"));
        for uid in items(&d[key]).iter().filter_map(id) {
            row(
                &mut html,
                &label(d, &uid),
                &link(&format!("https://discord.com/users/{uid}"), &uid),
            );
        }
    }
    if !items(&d["dm-history"]).is_empty() {
        html.push_str("<h2>DM contacts</h2>");
        for c in items(&d["dm-history"]) {
            if let Some(uid) = id(&c["user_id"]) {
                row(
                    &mut html,
                    c["user"].as_str().unwrap_or(&uid),
                    &link(&format!("https://discord.com/users/{uid}"), &uid),
                )
            }
        }
    }
    if d["guild_folders"].is_array() {
        html.push_str("<h2>Server folders</h2><p>Drag servers into this order in Discord.</p>");
        for f in items(&d["guild_folders"]) {
            let color = f["color"]
                .as_u64()
                .map(|c| format!(" · #{c:06x}"))
                .unwrap_or_default();
            let entries = items(&f["guild_ids"])
                .iter()
                .filter_map(id)
                .map(|uid| esc(names.get(&uid).copied().unwrap_or(&uid)))
                .collect::<Vec<_>>()
                .join(", ");
            row(
                &mut html,
                &format!("{}{color}", f["name"].as_str().unwrap_or("Unfoldered")),
                &entries,
            )
        }
    }
    if d["guild_folders"].is_array() || d["settings"].is_string() {
        save(
            "settings.json",
            &serde_json::to_vec_pretty(
                &json!({"guild_folders":d["guild_folders"],"settings":d["settings"]}),
            )?,
        )?;
        html.push_str("<p><a href=\"settings.json\">Saved settings</a> · Legacy GIF preferences are an opaque data block. This file is for reference only.</p>");
    }
    if !items(&d["warnings"]).is_empty() || !notices.is_empty() {
        html.push_str("<h2>Warnings</h2>");
        for m in items(&d["warnings"])
            .iter()
            .filter_map(V::as_str)
            .chain(notices.iter().map(String::as_str))
        {
            html.push_str(&format!("<aside>{}</aside>", esc(m)))
        }
    }
    html.push_str("</main></body></html>\n");
    save("index.html", html.as_bytes())?;
    for n in &notices {
        ui::warn(n)
    }
    ui::good(&format!(
        "Recovery page · {}",
        dir.join("index.html").display()
    ));
    ui::note("This folder contains decrypted personal data. Keep it private.");
    Ok(!notices.is_empty())
}
