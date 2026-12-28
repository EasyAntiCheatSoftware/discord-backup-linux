use serde_json::json;
use std::{fs::File, io::Write, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

// No real user, guild, message or credential data.
pub fn fixture(path: &Path, partial: bool) {
    let mut z = ZipWriter::new(File::create(path).unwrap());
    let mut entry = |key: &str, data: &[u8]| {
        z.start_file(key, SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    };
    let mut friends = (0..36)
        .map(|i| json!({"id":100+i,"type":1,"user":{"username":format!("contact{i}")}}))
        .collect::<Vec<_>>();
    for kind in 2..=4 {
        friends.push(json!({"id":200+kind,"type":kind}))
    }
    let user = json!({"id":"42","username":"orbit.demo","email":"EXCLUDED_EMAIL",
        "bio":"Hello <script>alert(1)</script>","relationships":friends,
        "settings":{"guild_folders":[{"name":"Studio","color":255,"guild_ids":["800","801"]}],"unrelated":"EXCLUDED_PREF"}});
    entry("Account/user.json", user.to_string().as_bytes());
    if !partial {
        let guilds = (0..24)
            .map(|n| ((800 + n).to_string(), json!(format!("Community {n}"))))
            .collect::<serde_json::Map<_, _>>();
        entry("Servers/index.json", json!(guilds).to_string().as_bytes());
        entry(
            "Servers/800/guild.json",
            br#"{"name":"Studio","id":"800","vanity_url_code":"example"}"#,
        );
    }
    for i in 0..18 {
        entry(
            &format!("Messages/c{i}/channel.json"),
            json!({"id":300+i,"type":"DM","recipients":["42",100+i]})
                .to_string()
                .as_bytes(),
        );
    }
    for i in 0..3 {
        entry(
            &format!("Messages/cg{i}/channel.json"),
            json!({"id":500+i,"type":"GROUP_DM","recipients":["42",110,119]})
                .to_string()
                .as_bytes(),
        );
    }
    entry("Messages/c10/messages.json", b"EXCLUDED_BODY");
    entry("../../unexpected", b"EXCLUDED_PATH");
    z.finish().unwrap();
}
