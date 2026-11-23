//! Laptop-only OAuth credentials and short-lived, single-device enrollment keys.
use anyhow::{ensure, Context, Result};
use rtc_remote_core::{
    enrollment::ConnectionCode, now, tailnet::validate_auth_key, PairTicket, PAIR_TTL,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Serialize, Deserialize)]
struct ClientConfig {
    client_id: String,
    client_secret: String,
    tags: Vec<String>,
    tailnet: String,
}
#[derive(Serialize, Deserialize)]
struct Grant {
    id: String,
    auth_key: String,
    pairing_secret: String,
    expires: u64,
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    config: Option<ClientConfig>,
    grant: Option<Grant>,
}
pub struct Provisioner {
    path: PathBuf,
    saved: Saved,
    api: Api,
    mock: bool,
    load_error: Option<String>,
}
impl Provisioner {
    pub fn load(directory: &Path, mock: bool) -> Result<Self> {
        let path = directory.join(if mock {
            "mock-provisioning.json"
        } else {
            "provisioning.json"
        });
        let loaded: Result<Saved> = if path.exists() {
            (|| {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(&path)?
                    .take(16385)
                    .read_to_end(&mut bytes)?;
                ensure!(bytes.len() <= 16384, "Phone sign-in settings are too large");
                let saved: Saved = serde_json::from_slice(&bytes)?;
                if let Some(config) = &saved.config {
                    config.validate()?;
                }
                Ok(saved)
            })()
        } else {
            Ok(Saved::default())
        };
        // Optional provisioning corruption must not take approved phones offline.
        // Leave the file untouched until an explicit configure/forget operation.
        let (saved, load_error) = match loaded {
            Ok(saved) => (saved, None),
            Err(_) => (
                Saved::default(),
                Some(
                    "Phone sign-in settings are unreadable; reconfigure them on the laptop".into(),
                ),
            ),
        };
        Ok(Self {
            path,
            saved,
            api: Api::new("https://api.tailscale.com/api/v2", true),
            mock,
            load_error,
        })
    }
    fn save(&self) -> Result<()> {
        crate::private_write(&self.path, &serde_json::to_vec(&self.saved)?)
    }
    pub fn summary(&self, network: &Value) -> Value {
        let current = tailnet(network).ok();
        json!({"configured":self.saved.config.is_some(),
            "ready":self.saved.config.as_ref().is_some_and(|c| Some(&c.tailnet)==current.as_ref()),
            "tailnet":self.saved.config.as_ref().map(|c| &c.tailnet),
            "tags":self.saved.config.as_ref().map(|c| &c.tags),"error":self.load_error})
    }
    pub fn configure(&mut self, input: &Value, network: &Value) -> Result<Value> {
        let config = ClientConfig {
            client_id: input["client_id"].as_str().unwrap_or_default().into(),
            client_secret: input["client_secret"].as_str().unwrap_or_default().into(),
            tags: input["tags"]
                .as_array()
                .context("Provide device tags")?
                .iter()
                .map(|v| v.as_str().map(String::from).context("Invalid device tag"))
                .collect::<Result<_>>()?,
            tailnet: tailnet(network)?,
        };
        config.validate()?;
        // Do not contact the control plane in --mock, even with supplied credentials.
        if !self.mock {
            self.api.token(&config)?;
        }
        if self.load_error.is_none() {
            self.revoke_grant()?;
        }
        let previous = self.saved.config.replace(config);
        if let Err(error) = self.save() {
            self.saved.config = previous;
            return Err(error);
        }
        self.load_error = None;
        Ok(self.summary(network))
    }
    pub fn configured(&self) -> bool {
        self.saved.config.is_some()
    }
    pub fn paired(&mut self, pairing_secret: &str) -> Result<()> {
        // A new QR may have been generated before this cleanup acquired the lock.
        if self
            .saved
            .grant
            .as_ref()
            .is_some_and(|g| rtc_remote_core::same(&g.pairing_secret, pairing_secret))
        {
            self.revoke_grant()?;
        }
        Ok(())
    }

    /// Revocation does not delete an already enrolled Tailscale device or app session.
    pub fn revoke_grant(&mut self) -> Result<()> {
        ensure!(
            self.load_error.is_none(),
            "Phone sign-in settings need to be reconfigured"
        );
        if let (Some(config), Some(grant)) = (&self.saved.config, &self.saved.grant) {
            if !self.mock && grant.expires > now() {
                self.api.revoke(config, &grant.id)?;
            }
        }
        self.saved.grant = None;
        self.save()
    }
    /// Local access changes must still succeed if the Tailscale API is offline.
    pub fn retire(&mut self, forget: bool) -> Result<bool> {
        let failed = self.revoke_grant().is_err();
        if forget {
            self.saved = Saved::default();
            self.save()
                .context("Could not remove saved phone sign-in authorization")?;
            self.load_error = None;
        }
        Ok(failed)
    }
    pub fn code(&mut self, ticket: &PairTicket, network: &Value) -> Result<Option<ConnectionCode>> {
        ensure!(
            self.load_error.is_none(),
            "Phone sign-in settings are unreadable; reconfigure them on the laptop"
        );
        let Some(config) = &self.saved.config else {
            return Ok(None);
        };
        ensure!(config.tailnet == tailnet(network)?, "Phone sign-in authorization belongs to a different tailnet; configure it again on the laptop");
        let reuse = self.saved.grant.as_ref().is_some_and(|g| {
            g.pairing_secret == ticket.secret
                && g.expires == ticket.expires
                && g.expires > now() + 30
        });
        if !reuse {
            self.revoke_grant()?;
            let config = self.saved.config.as_ref().unwrap();
            // This key can register one device and expires with the application ticket.
            let remaining = ticket.expires.saturating_sub(now());
            ensure!(
                (31..=PAIR_TTL).contains(&remaining),
                "Generate a fresh pairing code"
            );
            let (id, auth_key) = if self.mock {
                (
                    format!("mock-{}", rtc_remote_core::random_hex(8)),
                    format!("tskey-auth-{}", rtc_remote_core::random_hex(24)),
                )
            } else {
                self.api.create(config, remaining)?
            };
            self.saved.grant = Some(Grant {
                id,
                auth_key,
                pairing_secret: ticket.secret.clone(),
                expires: ticket.expires,
            });
            self.save()?;
        }
        Ok(Some(ConnectionCode::new(
            ticket.clone(),
            self.saved.grant.as_ref().unwrap().auth_key.clone(),
        )?))
    }
}
fn tailnet(network: &Value) -> Result<String> {
    ensure!(
        network["BackendState"] == "Running",
        "Sign in to Tailscale on the laptop first"
    );
    let t = network["CurrentTailnet"]["StableID"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| network["CurrentTailnet"]["Name"].as_str())
        .context("Tailscale has not reported the laptop tailnet yet")?;
    ensure!(safe_segment(t), "Invalid tailnet identifier");
    Ok(t.into())
}
fn safe_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
        && s != "."
        && s != ".."
}
impl ClientConfig {
    fn validate(&self) -> Result<()> {
        ensure!(safe_segment(&self.client_id), "Invalid OAuth client ID");
        ensure!(
            self.client_secret.starts_with("tskey-client-")
                && self.client_secret.len() <= 512
                && self.client_secret.len() > 13
                && self
                    .client_secret
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "Invalid OAuth client secret"
        );
        ensure!(
            !self.tags.is_empty() && self.tags.len() <= 8,
            "Choose 1–8 device tags authorized for this OAuth client"
        );
        for tag in &self.tags {
            ensure!(
                tag.strip_prefix("tag:").is_some_and(|s| !s.is_empty()
                    && s.len() <= 64
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))),
                "Invalid device tag; use tag:name"
            );
        }
        ensure!(safe_segment(&self.tailnet), "Invalid tailnet identifier");
        Ok(())
    }
}
struct Api {
    agent: ureq::Agent,
    base: String,
}
impl Api {
    fn new(base: &str, https: bool) -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(https)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(6)))
            .build();
        Self {
            agent: config.into(),
            base: base.into(),
        }
    }
    fn json(&self, mut response: ureq::http::Response<ureq::Body>) -> Result<Value> {
        let code = response.status().as_u16();
        ensure!((200..300).contains(&code), "Tailscale refused phone sign-in provisioning (HTTP {code}); check the OAuth auth_keys scope, device tags and tailnet");
        response
            .body_mut()
            .with_config()
            .limit(16384)
            .read_json()
            .map_err(|_| anyhow::anyhow!("Invalid response from Tailscale provisioning"))
    }
    fn token(&self, config: &ClientConfig) -> Result<String> {
        let response = self
            .agent
            .post(format!("{}/oauth/token", self.base))
            .send_form([
                ("grant_type", "client_credentials"),
                ("client_id", config.client_id.as_str()),
                ("client_secret", config.client_secret.as_str()),
                ("scope", "auth_keys"),
            ])
            .map_err(|_| {
                anyhow::anyhow!(
                    "Tailscale provisioning could not connect; no enrollment was retried"
                )
            })?;
        let value = self.json(response)?;
        let token = value["access_token"]
            .as_str()
            .context("Tailscale did not return an access token")?;
        ensure!(
            !token.is_empty() && token.len() <= 2048 && token.bytes().all(|b| b.is_ascii_graphic()),
            "Invalid Tailscale access token"
        );
        Ok(token.into())
    }
    fn create(&self, config: &ClientConfig, expiry: u64) -> Result<(String, String)> {
        let token = self.token(config)?;
        let response = self.agent.post(format!("{}/tailnet/{}/keys", self.base, config.tailnet))
            .header("Authorization",format!("Bearer {token}"))
            .send_json(json!({"capabilities":{"devices":{"create":{"reusable":false,"ephemeral":false,"preauthorized":false,"tags":config.tags}}},"expirySeconds":expiry,"description":"RTC Sleeper phone enrollment"}))
            .map_err(|_| anyhow::anyhow!("Tailscale enrollment key creation was interrupted; generate a new code to retry"))?;
        let value = self.json(response)?;
        let id = value["id"]
            .as_str()
            .context("Tailscale did not return a key ID")?;
        ensure!(safe_segment(id), "Invalid Tailscale key ID");
        let key = value["key"]
            .as_str()
            .context("Tailscale did not return an enrollment key")?;
        validate_auth_key(key)?;
        Ok((id.into(), key.into()))
    }
    fn revoke(&self, config: &ClientConfig, id: &str) -> Result<()> {
        ensure!(safe_segment(id), "Invalid Tailscale key ID");
        let token = self.token(config)?;
        let response = self.agent.delete(format!("{}/tailnet/{}/keys/{id}", self.base, config.tailnet))
            .header("Authorization",format!("Bearer {token}")).call()
            .map_err(|_| anyhow::anyhow!("Could not revoke the previous enrollment key; try again when Tailscale is reachable"))?;
        ensure!(
            response.status().is_success() || response.status().as_u16() == 404,
            "Tailscale could not revoke the previous enrollment key"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_validation_and_redacted_summary() {
        let network =
            json!({"BackendState":"Running","CurrentTailnet":{"StableID":"test-tailnet"}});
        let mut p = Provisioner {
            path: PathBuf::new(),
            saved: Saved::default(),
            api: Api::new("https://api.tailscale.com/api/v2", true),
            mock: true,
            load_error: None,
        };
        let config = ClientConfig {
            client_id: "client-test".into(),
            client_secret: "tskey-client-test-secret".into(),
            tags: vec!["tag:rtc-phone".into()],
            tailnet: "test-tailnet".into(),
        };
        config.validate().unwrap();
        p.saved.config = Some(config);
        let summary = p.summary(&network).to_string();
        assert!(!summary.contains("secret"));
        assert!(!summary.contains("client-test"));
        assert_eq!(p.summary(&network)["ready"], true);
        assert_eq!(
            p.summary(&json!({"BackendState":"Running","CurrentTailnet":{"StableID":"other"}}))
                ["ready"],
            false
        );
        p.saved.config.as_mut().unwrap().tags = vec!["tag:x/../../keys".into()];
        assert!(p.saved.config.as_ref().unwrap().validate().is_err());
    }
    #[test]
    fn api_creates_one_device_key_without_admin_credentials_in_key_request() {
        use std::{
            io::{BufRead, Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for index in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = std::io::BufReader::new(&mut stream);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line);
                }
                let length: usize = headers
                    .lines()
                    .find_map(|s| {
                        s.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .map(String::from)
                    })
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let response = if index == 0 {
                    assert!(headers.starts_with("POST /oauth/token "));
                    assert!(std::str::from_utf8(&body)
                        .unwrap()
                        .contains("scope=auth_keys"));
                    json!({"access_token":"test-access-token"})
                } else {
                    assert!(headers.starts_with("POST /tailnet/test-tailnet/keys "));
                    assert!(!headers.contains("tskey-client-"));
                    assert!(!std::str::from_utf8(&body)
                        .unwrap()
                        .contains("tskey-client-"));
                    let v: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(v["capabilities"]["devices"]["create"]["reusable"], false);
                    assert_eq!(
                        v["capabilities"]["devices"]["create"]["preauthorized"],
                        false
                    );
                    assert_eq!(v["expirySeconds"], 900);
                    json!({"id":"test-id","key":"tskey-auth-test-only"})
                }
                .to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    response.len(),
                    response
                )
                .unwrap();
            }
        });
        let api = Api::new(&format!("http://{address}"), false);
        let config = ClientConfig {
            client_id: "test".into(),
            client_secret: "tskey-client-test-only".into(),
            tags: vec!["tag:rtc-phone".into()],
            tailnet: "test-tailnet".into(),
        };
        let (id, key) = api.create(&config, 900).unwrap();
        assert_eq!(id, "test-id");
        assert_eq!(key, "tskey-auth-test-only");
        worker.join().unwrap();
    }

    #[test]
    fn api_rejects_redirects_and_does_not_echo_secret_error_bodies() {
        use std::{
            io::{BufRead, Read, Write},
            net::TcpListener,
        };
        for status in [302, 401] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let worker = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = std::io::BufReader::new(&mut stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                        length = size.trim().parse::<usize>().unwrap();
                    }
                }
                let mut input = vec![0; length];
                reader.read_exact(&mut input).unwrap();
                let secret = "tskey-client-secret-must-not-appear";
                write!(stream,"HTTP/1.1 {status} Error\r\nLocation: http://127.0.0.1:1/{secret}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{secret}",secret.len()).unwrap();
            });
            let api = Api::new(&format!("http://{address}"), false);
            let config = ClientConfig {
                client_id: "test".into(),
                client_secret: "tskey-client-test-only".into(),
                tags: vec!["tag:rtc-phone".into()],
                tailnet: "test-tailnet".into(),
            };
            let error = api.token(&config).unwrap_err().to_string();
            assert!(error.contains(&format!("HTTP {status}")));
            assert!(!error.contains("tskey-"));
            worker.join().unwrap();
        }
    }
}
