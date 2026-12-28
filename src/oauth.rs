//! Public-client OAuth. The browser sends the authorization code only to loopback.
use crate::{
    api::{Api, Client, agent, body},
    storage::{self, Secret, id, string},
    ui,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use url::Url;

const ADDRESS: &str = "127.0.0.1:53417";
pub const REDIRECT: &str = "http://127.0.0.1:53417/callback";
const SCOPES: [&str; 2] = ["identify", "guilds"];

fn access_token(input: &str) -> Result<&str> {
    let input = input.trim_matches([' ', '\t']);
    let token = match input.split_once(' ') {
        Some((scheme, value)) if scheme.eq_ignore_ascii_case("Bearer") => {
            value.trim_start_matches(' ')
        }
        _ => input,
    };
    let unpadded = token.trim_end_matches('=');
    ensure!(
        !unpadded.is_empty()
            && !token.eq_ignore_ascii_case("Bearer")
            && !token.eq_ignore_ascii_case("Bot")
            && token.len() <= 4096
            && unpadded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b)),
        "Enter one Discord OAuth2 access token, optionally prefixed with Bearer"
    );
    Ok(token)
}

fn authorized_user(api: &mut impl Api) -> Result<V> {
    let mut grant = api.get("/oauth2/@me")?;
    let scopes = grant["scopes"]
        .as_array()
        .context("Discord did not return OAuth2 scopes")?;
    for scope in SCOPES {
        ensure!(
            scopes.iter().any(|s| s == scope),
            "Missing {scope} permission. Authorize both identify and guilds or use browser sign-in"
        );
    }
    let expires = chrono::DateTime::parse_from_rfc3339(string(&grant["expires"]))
        .context("Discord did not return a valid token expiry")?;
    ensure!(
        expires > chrono::Utc::now(),
        "Access token expired. Sign in again"
    );
    let user = grant["user"].take();
    ensure!(
        id(&user["id"]).is_some() && user["username"].is_string() && user["bot"] != true,
        "Discord did not return an authorized user profile"
    );
    Ok(user)
}

pub fn prompt_login() -> Result<(Client, V)> {
    ui::note("Requires identify and guilds. This token is used for one run only.");
    let mut api = {
        let secret = ui::secret("Discord OAuth2 access token (hidden)")?;
        Client::new(access_token(&secret)?, false)?
    };
    let user = authorized_user(&mut api)?;
    Ok((api, user))
}

fn random() -> Result<String> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|_| anyhow::anyhow!("Random source unavailable"))?;
    Ok(B64.encode(b))
}
fn callback(line: &str, state: &str) -> Result<Option<String>> {
    let Some(target) = line
        .strip_prefix("GET ")
        .and_then(|s| s.split_once(' '))
        .map(|(url, _)| url)
    else {
        return Ok(None);
    };
    if !target.starts_with("/callback?") {
        return Ok(None);
    }
    let url = Url::parse(&format!("http://{ADDRESS}{target}"))?;
    let field = |key: &str| {
        let mut values = url.query_pairs().filter(|(k, _)| k == key);
        let v = values.next()?.1.into_owned();
        values.next().is_none().then_some(v)
    };
    if field("state").as_deref() != Some(state) {
        return Ok(None);
    }
    ensure!(
        field("iss").as_deref() == Some("https://discord.com"),
        "Unexpected authorization issuer"
    );
    ensure!(field("error").is_none(), "Sign-in declined");
    Ok(Some(
        field("code")
            .filter(|s| !s.is_empty())
            .context("Missing authorization code")?,
    ))
}
fn authorize(client: &str) -> Result<V> {
    let socket =
        TcpListener::bind(ADDRESS).context("Cannot start the local Discord sign-in callback")?;
    socket.set_nonblocking(true)?;
    let state = random()?;
    let verifier = Secret::new(random()?);
    let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse("https://discord.com/oauth2/authorize")?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("scope", "identify guilds"),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    ui::note("Sign in with Discord in your browser. This link expires in three minutes.");
    println!("  {url}");
    let _ = Command::new("xdg-open")
        .arg(url.as_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let start = Instant::now();
    loop {
        ui::check()?;
        ensure!(
            start.elapsed() < Duration::from_secs(180),
            "Sign-in timed out"
        );
        let (mut stream, _) = match socket.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            r => r?,
        };
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut req = String::new();
        let mut reader = BufReader::new((&stream).take(8192));
        let started = Instant::now();
        while started.elapsed().as_secs() < 3 {
            if reader.read_line(&mut req).unwrap_or(0) == 0 || req.ends_with("\r\n\r\n") {
                break;
            }
        }
        let host = req
            .lines()
            .any(|l| l.eq_ignore_ascii_case(&format!("host: {ADDRESS}")));
        if !host || !req.ends_with("\r\n\r\n") {
            continue;
        }
        let result = callback(req.lines().next().unwrap_or_default(), &state);
        let message = if matches!(result, Ok(Some(_))) {
            "200 OK\r\n\r\nReturn to Discord Backup to finish."
        } else {
            "400 Bad Request\r\n\r\nAuthorization not accepted."
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{}",
            message.lines().next().unwrap(),
            message.lines().last().unwrap()
        );
        if let Some(code) = result? {
            return exchange(&[
                ("client_id", client),
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &verifier),
                ("redirect_uri", REDIRECT),
            ]);
        }
    }
}
fn exchange(params: &[(&str, &str)]) -> Result<V> {
    let r=agent().post("https://discord.com/api/oauth2/token").send_form(params)
        .map_err(|_|anyhow::anyhow!("Discord authorization failed. Check your application, registered redirect and Public Client setting"))?;
    ensure!(r.status() == 200, "Unexpected OAuth response");
    let v: V = serde_json::from_slice(&body(r, 65536)?)?;
    ensure!(
        string(&v["token_type"]).eq_ignore_ascii_case("bearer")
            && SCOPES
                .iter()
                .all(|scope| string(&v["scope"]).split_whitespace().any(|s| s == *scope)),
        "Discord did not grant profile and server access"
    );
    Ok(v)
}
pub fn login(
    client_id: Option<&str>,
    session: Option<&Path>,
    save: Option<&Path>,
) -> Result<Client> {
    let (client, grant) = if let Some(path) = session {
        let file: V = serde_json::from_slice(&storage::read_file(path, 65536, true)?)?;
        let cid = id(&file["client_id"]).context("Invalid saved application ID")?;
        let refresh = file["refresh_token"]
            .as_str()
            .context("Invalid OAuth session")?;
        let grant = exchange(&[
            ("client_id", &cid),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
        ])?;
        (cid, grant)
    } else {
        let cid = if let Some(s) = client_id {
            s.to_owned()
        } else {
            ui::note(&format!(
                "Register this OAuth redirect in your Discord app  {REDIRECT}"
            ));
            ui::line("Application ID")?.trim().to_owned()
        };
        ensure!(
            id(&json!(cid)).is_some(),
            "Enter the numeric Discord application ID"
        );
        (cid.clone(), authorize(&cid)?)
    };
    let api = Client::new(string(&grant["access_token"]), false)?;
    if let Some(path) = session.or(save) {
        let refresh = grant["refresh_token"]
            .as_str()
            .context("No refresh grant. Enable Public Client")?;
        storage::write(
            path,
            &serde_json::to_vec(&json!({"client_id":client,"refresh_token":refresh}))?,
            session.is_some(),
        )?;
    }
    Ok(api)
}
#[cfg(test)]
mod tests {
    use super::*;

    struct MockGrant(V);
    impl Api for MockGrant {
        fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V> {
            assert_eq!(path, "/oauth2/@me");
            assert!(payload.is_none());
            Ok(self.0.clone())
        }
    }

    fn grant() -> MockGrant {
        MockGrant(json!({
            "scopes": ["guilds", "identify"],
            "expires": "2099-01-01T12:00:00.000000+00:00",
            "user": {"id": "42", "username": "orbit.demo", "avatar": "icon"},
            "application": {"id":"24"}
        }))
    }

    #[test]
    fn accepts_oauth_access_token_or_bearer_header_value() {
        for value in [
            "sample-ABC_12",
            " Bearer sample-ABC_12 ",
            "bearer  sample-ABC_12",
        ] {
            assert_eq!(access_token(value).unwrap(), "sample-ABC_12");
        }
    }

    #[test]
    fn rejects_bad_input_without_revealing_it() {
        for value in [
            "",
            "  ",
            "Bot fixture",
            "Bearer ",
            "fixture\r\nnext",
            "fixture word",
            "Bearer fixture=oops",
            &"x".repeat(4097),
        ] {
            let err = access_token(value).unwrap_err();
            assert!(!err.to_string().contains("fixture"));
        }
    }

    #[test]
    fn manual_login_returns_only_the_authorized_profile() {
        let mut response = grant();
        let user = authorized_user(&mut response).unwrap();
        assert_eq!(user, response.0["user"]);
        assert_eq!(user["avatar"], "icon");
    }

    #[test]
    fn manual_login_requires_both_scopes() {
        for scopes in [
            json!(["identify"]),
            json!(["guilds"]),
            json!(["identify", "guilds.join"]),
            V::Null,
        ] {
            let mut response = grant();
            response.0["scopes"] = scopes;
            assert!(authorized_user(&mut response).is_err());
        }
    }

    #[test]
    fn rejects_expired_or_invalid_grants() {
        for expiry in [json!("2020-01-01T00:00:00Z"), json!("invalid"), V::Null] {
            let mut response = grant();
            response.0["expires"] = expiry;
            assert!(authorized_user(&mut response).is_err());
        }
        for user in [
            V::Null,
            json!({"username":"demo"}),
            json!({"id":"42","username":"demo","bot":true}),
        ] {
            let mut response = grant();
            response.0["user"] = user;
            assert!(authorized_user(&mut response).is_err());
        }
    }

    #[test]
    fn binds_code_to_state_and_issuer() {
        let line = "GET /callback?code=ok&state=session&iss=https%3A%2F%2Fdiscord.com HTTP/1.1";
        assert_eq!(callback(line, "session").unwrap().unwrap(), "ok");
        assert!(callback(line, "different").unwrap().is_none());
        assert!(callback(&line.replace("discord.com", "elsewhere.example"), "session").is_err());
        assert!(callback(&line.replace("code=ok", "error=denied"), "session").is_err());
        assert!(callback(&line.replace("code=ok", "code=a&code=b"), "session").is_err());
        assert!(callback("GET / HTTP/1.1", "session").unwrap().is_none())
    }
}
