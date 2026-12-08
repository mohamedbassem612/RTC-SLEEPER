pub mod cache;
pub mod lan;
pub mod presence;
pub mod tailcat;
pub mod tailcat_ffi;
pub mod tailnet;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    time::{SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;

pub const PORT: u16 = 48187;
/// A pairing code is valid for this many seconds and works once.
pub const PAIR_TTL: u64 = 900;
pub const MAX_DEVICES: usize = 16;
pub const MAX_PENDING: usize = 4;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0; bytes];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}
pub fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairTicket {
    pub address: String,
    pub port: u16,
    pub secret: String,
    pub expires: u64,
}

impl PairTicket {
    pub fn new(address: String, port: u16) -> Self {
        Self {
            address,
            port,
            secret: random_hex(16),
            expires: now() + PAIR_TTL,
        }
    }

    /// The phrase deliberately contains no Tailcat address. A QR code is
    /// required to enroll a phone; the words are retained for the Qt UI only.
    fn bytes(&self) -> Result<Vec<u8>> {
        let mut b = vec![1];
        b.extend(self.port.to_be_bytes());

        let secret = hex::decode(&self.secret)?;
        ensure!(secret.len() == 16, "Invalid pairing secret");
        b.extend(secret);

        b.extend(self.expires.to_be_bytes());

        // Four reserved zero bytes keep the phrase at its existing 24 words.
        b.extend([0u8; 4]);

        let digest = Sha256::digest(&b);
        b.extend(&digest[..2]);
        ensure!(b.len() == 33, "Invalid pairing code layout");
        Ok(b)
    }

    fn qr_bytes(&self) -> Result<Vec<u8>> {
        ensure!(!self.address.is_empty(), "Missing Tailcat address");
        ensure!(self.address.len() <= u16::MAX as usize, "Tailcat address is too long");

        let mut b = vec![2];
        b.extend((self.address.len() as u16).to_be_bytes());
        b.extend(self.address.as_bytes());
        b.extend(self.port.to_be_bytes());

        let secret = hex::decode(&self.secret)?;
        ensure!(secret.len() == 16, "Invalid pairing secret");
        b.extend(secret);

        b.extend(self.expires.to_be_bytes());

        let digest = Sha256::digest(&b);
        b.extend(&digest[..2]);
        Ok(b)
    }

    pub fn uri(&self) -> Result<String> {
        Ok(format!(
            "rtcsleeper://pair/{}",
            URL_SAFE_NO_PAD.encode(self.qr_bytes()?)
        ))
    }

    pub fn phrase(&self) -> Result<String> {
        let b = self.bytes()?;
        let words = bip39::Language::English.word_list();

        Ok((0..24)
            .map(|i| {
                let mut n = 0usize;
                for bit in i * 11..(i + 1) * 11 {
                    n = (n << 1)
                        | ((b[bit / 8] >> (7 - bit % 8)) & 1) as usize;
                }
                words[n]
            })
            .collect::<Vec<_>>()
            .join(" "))
    }

    pub fn parse(code: &str, _allow_demo: bool) -> Result<Self> {
        let encoded = code
            .trim()
            .strip_prefix("rtcsleeper://pair/")
            .context("A QR code is required to enroll; the 24 words do not contain the Tailcat address")?;

        let b = URL_SAFE_NO_PAD.decode(encoded)?;
        ensure!(b.len() >= 1 + 2 + 2 + 16 + 8 + 2, "Invalid pairing QR code");
        ensure!(b[0] == 2, "Unsupported pairing code version");
        ensure!(
            Sha256::digest(&b[..b.len() - 2])[..2] == b[b.len() - 2..],
            "Pairing code checksum failed"
        );

        let address_len = u16::from_be_bytes([b[1], b[2]]) as usize;
        let address_start = 3;
        let address_end = address_start + address_len;
        let metadata_end = address_end + 2 + 16 + 8;

        ensure!(
            address_len > 0 && metadata_end + 2 == b.len(),
            "Invalid pairing QR code layout"
        );

        let address = std::str::from_utf8(&b[address_start..address_end])?
            .to_string();

        // Address syntax validation must be performed by the Tailcat parser
        // before this ticket is used to establish a client connection.
        ensure!(!address.trim().is_empty(), "Invalid Tailcat address");

        let port = u16::from_be_bytes([
            b[address_end],
            b[address_end + 1],
        ]);
        ensure!(port > 0, "Invalid port");

        let secret_start = address_end + 2;
        let secret_end = secret_start + 16;
        let expires = u64::from_be_bytes(
            b[secret_end..secret_end + 8].try_into()?
        );

        ensure!(expires > now(), "Pairing code expired; generate a new one");

        Ok(Self {
            address,
            port,
            secret: hex::encode(&b[secret_start..secret_end]),
            expires,
        })
    }

    pub fn qr_png(&self) -> Result<Vec<u8>> {
        let qr = qrcode::QrCode::new(self.uri()?.as_bytes())?;
        let img = qr
            .render::<image::Luma<u8>>()
            .min_dimensions(320, 320)
            .build();

        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub device: String,
    pub address: String,
    pub port: u16,

    // Kept out of the JSON protocol. Store::peer_keys persists this binding.
    #[serde(skip)]
    pub peer_key: String,
}

impl Session {
    pub fn request(&self, op: &str, payload: Value) -> Value {
        json!({
            "op": op,
            "payload": payload,
            "token": self.token,
            "at": now(),
            "id": random_hex(16)
        })
    }
}
#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    pub sessions: Vec<Session>,
    /// Replay window. Memory only: never written to disk.
    #[serde(skip)]
    pub seen: Vec<(String, u64)>,
    #[serde(default)]
    pub pairing: Option<PairTicket>,
    #[serde(default)]
    pub blocked: Vec<String>,
    /// Authenticated Tailcat peer key indexed by session token.
    #[serde(default)]
    pub peer_keys: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub remote_disabled: bool,
}
pub fn device_id(session: &Session) -> String {
    hex::encode(Sha256::digest(session.token.as_bytes()))[..16].to_string()
}
pub trait Backend: Send {
    fn execute(&mut self, op: &str, payload: &Value, device: &str) -> Result<Value>;
}
pub struct Server<B: Backend> {
    pub store: Store,
    pub backend: B,
    /// Accept loopback / emulator pairing tickets (mock mode only).
    pub allow_demo: bool,
}
pub enum Authorized {
    /// Fully handled while the caller holds the server lock (pairing).
    Done(Value),
    /// Authorized command. Run it WITHOUT holding the server lock.
    Run {
        op: String,
        payload: Value,
        device: String,
    },
}
impl<B: Backend> Server<B> {
    pub fn handle(&mut self, r: &Value, peer_key: Option<&str>) -> Result<Value> {
        match self.authorize(r, peer_key)? {
            Authorized::Done(v) => Ok(v),
            Authorized::Run {
                op,
                payload,
                device,
            } => self.backend.execute(&op, &payload, &device),
        }
    }
pub fn authorize(
    &mut self,
    r: &Value,
    peer_key: Option<&str>,
) -> Result<Authorized> {
        ensure!(
            !self.store.remote_disabled,
            "Remote access is disabled on the laptop"
        );
        let op = r["op"].as_str().context("Missing operation")?;
        if op == "pair" {
            let supplied = PairTicket::parse(
                r["code"].as_str().context("Missing pairing code")?,
                self.allow_demo,
            )?;

            // A real server only pairs the Tailcat identity it authenticated. Mock mode
            // (serve --mock) has no Tailcat transport, so the pairing records a fixed
            // identity instead; every other mode still requires the real peer key.
            let peer_key = match peer_key.filter(|key| !key.is_empty()) {
                Some(key) => key.to_owned(),
                None => {
                    ensure!(
                        self.allow_demo,
                        "Missing authenticated Tailcat peer identity"
                    );
                    format!("mock-{}", supplied.secret)
                }
            };

            let ticket = self
                .store
                .pairing
                .clone()
                .context("No active pairing code; generate a new one on the laptop")?;

            let t = now();
            ensure!(
                ticket.expires > t
                    && ticket.expires <= t + PAIR_TTL + 60
                    && supplied.address == ticket.address
                    && supplied.port == ticket.port
                    && supplied.expires == ticket.expires
                    && same(&supplied.secret, &ticket.secret),
                "Pairing code rejected or expired; generate a new one"
            );

            let device = r["device"].as_str().context("Missing device name")?;
            ensure!(
                !device.is_empty()
                    && device.len() <= 80
                    && !device.chars().any(char::is_control),
                "Invalid device name"
            );

            // A phone that pairs again replaces its own earlier unapproved entry.
            // Approved devices are never evicted by a new pairing.
            let waiting = self.store.blocked.clone();

            let replaced = self
                .store
                .sessions
                .iter()
                .filter(|s| {
                    s.device == device && waiting.contains(&device_id(s))
                })
                .map(|s| s.token.clone())
                .collect::<Vec<_>>();

            self.store.sessions.retain(|s| {
                !(s.device == device && waiting.contains(&device_id(s)))
            });

            for token in replaced {
                self.store.peer_keys.remove(&token);
            }

            let live = self
                .store
                .sessions
                .iter()
                .map(device_id)
                .collect::<HashSet<_>>();

            self.store.blocked.retain(|id| live.contains(id));

            let pending = self
                .store
                .sessions
                .iter()
                .filter(|s| self.store.blocked.contains(&device_id(s)))
                .count();

            ensure!(
                pending < MAX_PENDING,
                "Too many devices are waiting for approval; remove them on the laptop"
            );

            ensure!(
                self.store.sessions.len() < MAX_DEVICES,
                "Device limit reached; remove unused devices on the laptop"
            );

            let session = Session {
                token: random_hex(32),
                device: device.into(),
                address: ticket.address,
                port: ticket.port,
                peer_key: peer_key.clone(),
            };

            self.store
                .peer_keys
                .insert(session.token.clone(), peer_key);

            self.store.blocked.push(device_id(&session));
            self.store.sessions.push(session.clone());

            // Single use: the code is burned as soon as it pairs a phone.
            self.store.pairing = None;

            return Ok(Authorized::Done(serde_json::to_value(session)?));
        }
        let token = r["token"].as_str().context("Not paired")?;
        let session = self
            .store
            .sessions
            .iter()
            .find(|s| same(&s.token, token))
            .context("Device not authorized")?
            .clone();
        ensure!(
            !self.store.blocked.contains(&device_id(&session)),
            "Waiting for laptop approval, or device access is blocked. Use Settings > Remote Control > Allow selected on the laptop."
        );

        // A tailcat connection must present the key the session was paired with.
        // The LAN fast path authenticates the same session by its token instead,
        // so it arrives without a peer key and is not held to this check.
        if let Some(authenticated_key) = peer_key.filter(|key| !key.is_empty()) {
            let stored_key = self
                .store
                .peer_keys
                .get(&session.token)
                .context("Device has no stored Tailcat identity; pair it again")?;

            ensure!(
                same(stored_key, authenticated_key),
                "Authenticated Tailcat device does not match this session"
            );
        }
        let at = r["at"].as_u64().context("Missing command timestamp")?;
        ensure!(
            now().abs_diff(at) <= 30,
            "Command expired; refresh and retry explicitly"
        );
        let id = r["id"].as_str().context("Missing request id")?;
        ensure!(
            id.len() == 32 && hex::decode(id).is_ok(),
            "Invalid request id"
        );
        self.store.seen.retain(|(_, at)| now().abs_diff(*at) <= 60);
        ensure!(
            !self.store.seen.iter().any(|(seen, _)| seen == id),
            "Duplicate request blocked"
        );
        validate_operation(op, &r["payload"])?;
        self.store.seen.push((id.into(), at));
        Ok(Authorized::Run {
            op: op.into(),
            payload: r["payload"].clone(),
            device: session.device,
        })
    }
}
pub fn validate_operation(op: &str, p: &Value) -> Result<()> {
    ensure!(p.is_object(), "Payload must be an object");
    match op {
        "status" | "pause" | "cancel" | "sleep-now" => {
            ensure!(p.as_object().unwrap().is_empty(), "Unexpected fields")
        }
        "logs" => {
            let o = p.as_object().unwrap();
            ensure!(o.keys().all(|k| k == "limit"), "Unexpected log fields");
            if let Some(v) = o.get("limit") {
                let n = v.as_u64().context("Invalid log limit")?;
                ensure!((1..=2000).contains(&n), "Invalid log limit");
            }
        }
        "resume" => ensure!(
            p.as_object().unwrap().is_empty(),
            "Unexpected resume fields"
        ),
        "schedule" => {
            let fields = p
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<HashSet<_>>();
            ensure!(
                fields == HashSet::from(["sleep_time", "wake_time", "now", "days"]),
                "Invalid schedule fields"
            );
            for k in ["sleep_time", "wake_time"] {
                let s = p[k].as_str().context("Invalid time")?;
                ensure!(
                    s.len() == 5
                        && s.as_bytes()[2] == b':'
                        && s.bytes()
                            .enumerate()
                            .all(|(i, b)| i == 2 || b.is_ascii_digit()),
                    "Use HH:MM time"
                );
                ensure!(
                    s[..2].parse::<u8>()? < 24 && s[3..].parse::<u8>()? < 60,
                    "Invalid hour or minute"
                );
            }
            ensure!(p["now"].is_boolean(), "Invalid Sleep Now value");
            let days = p["days"].as_array().context("Invalid repeat days")?;
            let mut seen = HashSet::new();
            for day in days {
                let d = day.as_u64().context("Invalid weekday")?;
                ensure!(d < 7 && seen.insert(d), "Invalid repeat weekday");
            }
            ensure!(
                !p["now"].as_bool().unwrap() || days.is_empty(),
                "Sleep Now cannot repeat"
            );
            ensure!(
                p["now"] == true || p["sleep_time"] != p["wake_time"],
                "Sleep and wake times must differ"
            );
        }
        _ => bail!("Unsupported operation"),
    }
    Ok(())
}
pub fn exchange<S: Read + Write>(stream: &mut S, r: &Value) -> Result<Value> {
    stream.write_all(&serde_json::to_vec(r)?)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut bytes = Vec::new();
    BufReader::new(stream.take(1_048_577)).read_until(b'\n', &mut bytes)?;
    ensure!(bytes.len() <= 1_048_576, "Response too large");
    let reply: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        reply["ok"] == true,
        "{}",
        reply["error"].as_str().unwrap_or("Remote request failed")
    );
    Ok(reply["result"].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = "test-peer-key";
    struct Fake {
        writes: usize,
    }
    impl Backend for Fake {
        fn execute(&mut self, op: &str, _: &Value, _: &str) -> Result<Value> {
            self.writes += 1;
            Ok(json!({"status":op}))
        }
    }
    fn server() -> Server<Fake> {
        Server {
            store: Store {
                pairing: Some(PairTicket::new("test-address".into(), PORT)),
                ..Store::default()
            },
            backend: Fake { writes: 0 },
            allow_demo: false,
        }
    }
    #[test]
    fn qr_and_phrase_same_ticket() {
        let t = server().store.pairing.unwrap();
        let p = PairTicket::parse(&t.uri().unwrap(), false).unwrap();
        assert_eq!(p.secret, t.secret);
        assert_eq!(p.address, t.address);
        assert_eq!(p.port, t.port);
        // The 24 words cannot hold an address, so they never enroll on their own.
        assert!(PairTicket::parse(&t.phrase().unwrap(), false).is_err());
        assert!(t.qr_png().unwrap().starts_with(b"\x89PNG"));
        let pixels = image::load_from_memory(&t.qr_png().unwrap())
            .unwrap()
            .to_luma8();
        let mut scanner = quircs::Quirc::default();
        let code = scanner
            .identify(
                pixels.width() as usize,
                pixels.height() as usize,
                pixels.as_raw(),
            )
            .next()
            .unwrap()
            .unwrap();
        let decoded = String::from_utf8(code.decode().unwrap().payload).unwrap();
        assert_eq!(PairTicket::parse(&decoded, false).unwrap().secret, t.secret);
    }
    #[test]
    fn checksum_and_tampered_code_rejected() {
        let mut t = server().store.pairing.unwrap();
        let mut bytes = URL_SAFE_NO_PAD.decode(t.uri().unwrap().trim_start_matches("rtcsleeper://pair/")).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        assert!(PairTicket::parse(&format!("rtcsleeper://pair/{}", URL_SAFE_NO_PAD.encode(&bytes)), false).is_err());
        assert!(PairTicket::parse("hello world", false).is_err());
        assert!(PairTicket::parse(&t.phrase().unwrap(), false).is_err());
        t.expires = now() - 1;
        assert!(PairTicket::parse(&t.uri().unwrap(), true).is_err());
    }
    #[test]
    fn single_use_pairing_access_control_and_replay() {
        let mut s = server();
        let code = s.store.pairing.as_ref().unwrap().uri().unwrap();
        let req = json!({"op":"pair","code":code,"device":"Android test"});
        let session: Session = serde_json::from_value(s.handle(&req, Some(TEST_KEY)).unwrap()).unwrap();
        assert!(s.handle(&req, Some(TEST_KEY)).is_err(), "code must be single use");
        assert!(s.handle(&session.request("status", json!({})), Some(TEST_KEY)).is_err());
        s.store.blocked.clear();
        s.store.remote_disabled = true;
        assert!(s.handle(&session.request("status", json!({})), Some(TEST_KEY)).is_err());
        s.store.remote_disabled = false;
        let req = session.request("status", json!({}));
        assert!(s.handle(&req, Some(TEST_KEY)).is_ok());
        assert!(s.handle(&req, Some(TEST_KEY)).is_err());
        let mut stale = session.request("pause", json!({}));
        stale["at"] = json!(now() - 60);
        assert!(s.handle(&stale, Some(TEST_KEY)).is_err());
        assert_eq!(s.backend.writes, 1);
        let mut bad = session.request("cancel", json!({}));
        bad["token"] = json!("bad");
        assert!(s.handle(&bad, Some(TEST_KEY)).is_err());
    }
    fn pair_request(s: &Server<Fake>, name: &str) -> Value {
        let code = s.store.pairing.as_ref().unwrap().uri().unwrap();
        json!({"op":"pair","code":code,"device":name})
    }
    #[test]
    fn expired_and_legacy_codes_rejected() {
        let mut s = server();
        let mut t = s.store.pairing.clone().unwrap();
        t.expires = now() - 1;
        s.store.pairing = Some(t.clone());
        assert!(s.handle(&pair_request(&s, "Phone"), Some(TEST_KEY)).is_err());
        t.expires = u64::MAX; // legacy never-expiring ticket from an old store
        s.store.pairing = Some(t);
        assert!(s.handle(&pair_request(&s, "Phone"), Some(TEST_KEY)).is_err());
        assert!(s.store.sessions.is_empty());
    }
    #[test]
    fn pairing_requires_the_tailcat_peer_key_except_in_mock_mode() {
        let mut s = server();
        assert!(s.handle(&pair_request(&s, "Phone"), None).is_err());
        assert!(s.handle(&pair_request(&s, "Phone"), Some("")).is_err());
        assert!(s.store.sessions.is_empty());

        // serve --mock has no Tailcat transport, so it pairs and records a fixed identity.
        s.allow_demo = true;
        let v = s.handle(&pair_request(&s, "Phone"), None).unwrap();
        let token = v["token"].as_str().unwrap().to_string();
        // The peer key stays out of the reply; it is kept in the store only.
        assert!(v.get("peer_key").is_none());
        let stored = s.store.sessions.iter().find(|x| x.token == token).unwrap();
        assert!(stored.peer_key.starts_with("mock-"));
        assert_eq!(s.store.peer_keys.get(&token), Some(&stored.peer_key));
    }

    #[test]
    fn pending_devices_capped_and_deduplicated() {
        let mut s = server();
        let mut first = None;
        for i in 0..MAX_PENDING {
            s.store.pairing = Some(PairTicket::new("test-address".into(), PORT));
            let v = s.handle(&pair_request(&s, &format!("Phone {i}")), Some(TEST_KEY)).unwrap();
            first.get_or_insert(v);
        }
        s.store.pairing = Some(PairTicket::new("test-address".into(), PORT));
        assert!(s.handle(&pair_request(&s, "One too many"), Some(TEST_KEY)).is_err());
        // Same name pairing again replaces its own unapproved entry.
        assert!(s.handle(&pair_request(&s, "Phone 0"), Some(TEST_KEY)).is_ok());
        assert_eq!(s.store.sessions.len(), MAX_PENDING);
        assert_eq!(s.store.blocked.len(), MAX_PENDING);
    }
    #[test]
    fn approved_device_not_evicted_by_same_name() {
        let mut s = server();
        let v = s.handle(&pair_request(&s, "Pixel"), Some(TEST_KEY)).unwrap();
        let session: Session = serde_json::from_value(v).unwrap();
        s.store.blocked.clear();
        s.store.pairing = Some(PairTicket::new("test-address".into(), PORT));
        s.handle(&pair_request(&s, "Pixel"), Some(TEST_KEY)).unwrap();
        assert!(s.store.sessions.iter().any(|x| x.token == session.token));
        assert_eq!(s.store.sessions.len(), 2);
    }
    #[test]
    fn authorize_never_runs_backend() {
        let mut s = server();
        let v = s.handle(&pair_request(&s, "Pixel"), Some(TEST_KEY)).unwrap();
        let session: Session = serde_json::from_value(v).unwrap();
        s.store.blocked.clear();
        let a = s.authorize(&session.request("status", json!({})), Some(TEST_KEY)).unwrap();
        assert!(matches!(a, Authorized::Run { .. }));
        assert_eq!(s.backend.writes, 0);
    }
    #[test]
    fn validate_inputs_and_whitelist() {
        for p in [
            json!({"sleep_time":"73:00","wake_time":"07:00","now":false,"days":[]}),
            json!({"sleep_time":"23:00","wake_time":"07:00","now":true,"days":[1]}),
        ] {
            assert!(validate_operation("schedule", &p).is_err());
        }
        assert!(validate_operation("shutdown", &json!({})).is_err());
        assert!(validate_operation("resume", &json!({"replace_alarm":true})).is_err());
        assert!(validate_operation("logs", &json!({"limit":"5"})).is_err());
        assert!(validate_operation("logs", &json!({"limit":0})).is_err());
        assert!(validate_operation("logs", &json!({})).is_ok());
    }
}
