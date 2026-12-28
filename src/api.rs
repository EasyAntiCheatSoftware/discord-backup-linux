use crate::{
    storage::{Secret, id, string},
    ui,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value as V;
use std::{
    io::Read,
    thread,
    time::{Duration, Instant},
};

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(0)
        .user_agent(concat!(
            "DiscordBot (",
            env!("CARGO_PKG_REPOSITORY"),
            ", ",
            env!("CARGO_PKG_VERSION"),
            ")"
        ))
        .timeout_connect(Duration::from_secs(8))
        .timeout(Duration::from_secs(25))
        .build()
}
pub fn body(r: ureq::Response, cap: usize) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    r.into_reader().take((cap + 1) as u64).read_to_end(&mut b)?;
    ensure!(b.len() <= cap, "Discord response exceeded size limit");
    Ok(b)
}
pub fn image(user: &str, field: &str, hash: &str) -> Result<Vec<u8>> {
    ensure!(
        user.bytes().all(|c| c.is_ascii_digit())
            && matches!(field, "avatar" | "banner")
            && hash.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
        "Invalid image reference"
    );
    let ext = if hash.starts_with("a_") { "gif" } else { "png" };
    let r = agent()
        .get(&format!(
            "https://cdn.discordapp.com/{field}s/{user}/{hash}.{ext}?size=1024"
        ))
        .call()
        .map_err(|_| anyhow::anyhow!("Profile image unavailable"))?;
    ensure!(r.status() == 200, "Unexpected image response");
    body(r, 10 * 1024 * 1024)
}

pub trait Api {
    fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V>;
    fn get(&mut self, path: &str) -> Result<V> {
        self.request(path, None)
    }
    fn post(&mut self, path: &str, payload: &V) -> Result<V> {
        self.request(path, Some(payload))
    }
}
pub struct Client {
    http: ureq::Agent,
    auth: Secret,
    resume: Instant,
    notice: Option<Instant>,
    pub limits: u32,
    pub waited: f64,
}
fn duration(seconds: f64) -> Result<Duration> {
    ensure!(
        (0.0..=120.).contains(&seconds),
        "Discord requested a long or invalid wait. Try again later"
    );
    Ok(Duration::from_secs_f64(seconds + 0.05))
}
fn delay(r: &ureq::Response) -> Result<f64> {
    let mut secs: f64 = 0.;
    for x in [r.header("Retry-After"), r.header("X-RateLimit-Reset-After")]
        .into_iter()
        .flatten()
    {
        let n = x.parse::<f64>()?;
        duration(n)?;
        secs = secs.max(n);
    }
    Ok(secs)
}
fn retry(headers: f64, value: &V, attempt: i32) -> Result<Duration> {
    ensure!(attempt < 5, "Discord rate limit persisted. Try again later");
    let server = match value.get("retry_after") {
        Some(v) => v.as_f64().context("Invalid retry delay")?,
        None => 0.,
    };
    duration(server)?;
    duration(headers.max(server).max(2_f64.powi(attempt - 1)))
}
impl Client {
    pub fn new(key: &str, bot: bool) -> Result<Self> {
        let key = if bot {
            key.strip_prefix("Bot ").unwrap_or(key)
        } else {
            key
        };
        ensure!(
            !key.is_empty() && key.len() <= 4096 && key.bytes().all(|x| x.is_ascii_graphic()),
            "Invalid authorization"
        );
        let kind = if bot { "Bot" } else { "Bearer" };
        Ok(Self {
            http: agent(),
            auth: Secret::new(format!("{kind} {key}")),
            resume: Instant::now(),
            notice: None,
            limits: 0,
            waited: 0.,
        })
    }
    fn wait(&mut self) -> Result<()> {
        let now = Instant::now();
        if self.resume > now {
            let secs = (self.resume - now).as_secs_f64();
            if secs > 0.5 && self.notice.is_none_or(|t| t.elapsed().as_secs() >= 30) {
                ui::note(&format!("Discord cooldown · waiting {secs:.1}s"));
                self.notice = Some(now)
            }
            while let Some(left) = self.resume.checked_duration_since(Instant::now()) {
                ui::check()?;
                thread::sleep(left.min(Duration::from_millis(100)));
            }
            self.waited += now.elapsed().as_secs_f64()
        }
        Ok(())
    }
}
impl Api for Client {
    fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V> {
        ensure!(
            path.starts_with('/') && !path.starts_with("//"),
            "Invalid endpoint"
        );
        ensure!(
            payload.is_none() || self.auth.starts_with("Bot "),
            "User authorization is read-only"
        );
        let mut retries = 0;
        let mut throttles = 0;
        loop {
            self.wait()?;
            ui::check()?;
            let req = self
                .http
                .request(
                    if payload.is_some() { "POST" } else { "GET" },
                    &format!("https://discord.com/api/v10{path}"),
                )
                .set("Authorization", &self.auth);
            let res = match payload {
                Some(v) => req.send_json(v),
                None => req.call(),
            };
            let r = match res {
                Ok(r) | Err(ureq::Error::Status(_, r)) => r,
                Err(_) => bail!("Discord connection failed. Check any changes before retrying"),
            };
            let status = r.status();
            if status == 401 && path == "/oauth2/@me" {
                bail!(
                    "Discord rejected the OAuth2 access token. Check its expiry or use browser sign-in"
                );
            }
            if status == 429 {
                self.limits += 1;
                throttles += 1;
                let headers = delay(&r)?;
                let v: V = serde_json::from_slice(&body(r, 65536)?).unwrap_or_default();
                self.resume = Instant::now() + retry(headers, &v, throttles)?;
                continue;
            }
            if status >= 500 && payload.is_none() && retries < 2 {
                retries += 1;
                self.resume = Instant::now() + Duration::from_secs(retries);
                continue;
            }
            if r.header("X-RateLimit-Remaining") == Some("0") {
                self.resume = Instant::now() + duration(delay(&r)?.max(0.1))?;
            }
            let v: V = serde_json::from_slice(&body(r, 8 * 1024 * 1024)?).unwrap_or_default();
            ensure!(
                v.get("captcha_key").is_none(),
                "Discord requires verification. Complete it in Discord"
            );
            ensure!(
                (200..300).contains(&status),
                "Discord returned HTTP {status}. Check authorization and permissions"
            );
            ensure!(v.is_object() || v.is_array(), "Unexpected Discord response");
            return Ok(v);
        }
    }
}

pub fn guilds(api: &mut impl Api, output: &mut Vec<V>) -> Result<()> {
    let mut after = 0u64;
    let mut known = std::collections::HashSet::new();
    loop {
        let page = api.get(&format!("/users/@me/guilds?limit=200&after={after}"))?;
        let entries = page.as_array().context("Missing server list")?;
        let old = after;
        for g in entries {
            let uid = id(&g["id"]).context("Invalid server ID")?;
            after = after.max(uid.parse()?);
            if known.insert(uid.clone()) {
                ensure!(g["name"].is_string(), "Invalid server name");
                output.push(serde_json::json!({"id":uid,"name":string(&g["name"])}));
            }
        }
        if entries.len() < 200 {
            return Ok(());
        }
        ensure!(
            after > old && output.len() < 100_000,
            "Discord did not finish paginating servers"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Pages {
        repeated: bool,
    }
    impl Api for Pages {
        fn request(&mut self, path: &str, payload: Option<&V>) -> Result<V> {
            assert!(payload.is_none());
            if path.ends_with("after=0") || self.repeated {
                return Ok(V::Array(
                    (1..=200)
                        .map(|id| json!({"id":id,"name":"fixture"}))
                        .collect(),
                ));
            }
            assert!(path.ends_with("after=200"));
            Ok(json!([{"id":"200","name":"duplicate"},{"id":"201","name":"last"}]))
        }
    }
    #[test]
    fn paginates_without_duplicates() {
        let mut out = vec![];
        guilds(&mut Pages { repeated: false }, &mut out).unwrap();
        assert_eq!(out.len(), 201);
        assert!(guilds(&mut Pages { repeated: true }, &mut vec![]).is_err())
    }
    #[test]
    fn waits_for_longest_deadline() {
        let r:ureq::Response="HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nX-RateLimit-Reset-After: 1.3\r\n\r\n".parse().unwrap();
        assert_eq!(delay(&r).unwrap(), 2.);
        assert!(duration(0.25).unwrap().as_secs_f64() >= 0.25);
        assert!(duration(120.01).is_err() && duration(f64::NAN).is_err());
        assert_eq!(
            retry(2., &json!({"retry_after":3.5}), 1)
                .unwrap()
                .as_secs_f64(),
            3.55
        );
        assert!(retry(2., &json!({"retry_after":200}), 2).is_err());
        assert!(retry(2., &json!({}), 5).is_err());
    }
    #[test]
    fn read_only_oauth_rejects_posts_and_bad_headers() {
        assert!(Client::new("x\ny", false).is_err());
        assert!(Client::new("", true).is_err());
        assert!(
            Client::new("sample", false)
                .unwrap()
                .post("/users/@me", &json!({}))
                .is_err()
        )
    }
}
