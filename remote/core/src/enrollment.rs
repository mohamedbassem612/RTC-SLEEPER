//! Portable phone sign-in codes. Administrative OAuth credentials are never encoded.
use crate::{tailnet::validate_auth_key, PairTicket};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};

pub struct ConnectionCode {
    pub pairing: PairTicket,
    pub auth_key: Option<String>,
}
impl ConnectionCode {
    pub fn new(pairing: PairTicket, auth_key: String) -> Result<Self> {
        validate_auth_key(&auth_key)?;
        Ok(Self {
            pairing,
            auth_key: Some(auth_key),
        })
    }
    fn bytes(&self) -> Result<Vec<u8>> {
        let key = self.auth_key.as_deref().unwrap_or_default();
        validate_auth_key(key)?;
        let mut bytes = vec![2];
        bytes.extend((key.len() as u16).to_be_bytes());
        bytes.extend(self.pairing.bytes()?);
        bytes.extend(key.as_bytes());
        let hash = Sha256::digest(&bytes);
        bytes.extend(&hash[..4]);
        Ok(bytes)
    }
    pub fn uri(&self) -> Result<String> {
        Ok(format!(
            "rtcsleeper://connect/{}",
            URL_SAFE_NO_PAD.encode(self.bytes()?)
        ))
    }
    pub fn phrase(&self) -> Result<String> {
        Ok(words(&self.bytes()?))
    }
    pub fn qr_png(&self) -> Result<Vec<u8>> {
        let qr = qrcode::QrCode::new(self.uri()?.as_bytes())?;
        let img = qr
            .render::<image::Luma<u8>>()
            .min_dimensions(400, 400)
            .build();
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(img).write_to(&mut out, image::ImageFormat::Png)?;
        Ok(out.into_inner())
    }
    /// Legacy 24-word pairing codes still work for already enrolled phones.
    pub fn parse(code: &str, allow_demo: bool) -> Result<Self> {
        ensure!(code.len() <= 8192, "Connection code is too long");
        let code = code.trim();
        let bytes = if let Some(payload) = code.strip_prefix("rtcsleeper://connect/") {
            URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| anyhow::anyhow!("Invalid connection code"))?
        } else if code.split_whitespace().count() > 24 {
            let list = bip39::Language::English.word_list();
            let input = code.to_ascii_lowercase();
            let input = input.split_whitespace().collect::<Vec<_>>();
            ensure!(input.len() <= 410, "Connection phrase is too long");
            let mut bytes = vec![0u8; (input.len() * 11).div_ceil(8)];
            for (i, word) in input.iter().enumerate() {
                let n = list
                    .binary_search(word)
                    .map_err(|_| anyhow::anyhow!("Unknown connection word"))?;
                for j in 0..11 {
                    let bit = i * 11 + j;
                    bytes[bit / 8] |= (((n >> (10 - j)) & 1) as u8) << (7 - bit % 8);
                }
            }
            ensure!(bytes.len() >= 3, "Invalid connection phrase");
            let size = 40 + u16::from_be_bytes([bytes[1], bytes[2]]) as usize;
            ensure!(size <= bytes.len(), "Incomplete connection phrase");
            bytes.truncate(size);
            ensure!(
                words(&bytes) == input.join(" "),
                "Invalid connection phrase padding"
            );
            bytes
        } else {
            return Ok(Self {
                pairing: PairTicket::parse(code, allow_demo)?,
                auth_key: None,
            });
        };
        ensure!(
            bytes.len() >= 40 && bytes[0] == 2,
            "Unsupported connection code"
        );
        let key_len = u16::from_be_bytes([bytes[1], bytes[2]]) as usize;
        ensure!(
            bytes.len() == 40 + key_len && key_len <= 512,
            "Invalid connection code length"
        );
        let end = bytes.len() - 4;
        ensure!(
            Sha256::digest(&bytes[..end])[..4] == bytes[end..],
            "Connection code checksum failed"
        );
        let pairing = PairTicket::parse(
            &format!(
                "rtcsleeper://pair/{}",
                URL_SAFE_NO_PAD.encode(&bytes[3..36])
            ),
            allow_demo,
        )?;
        let key = std::str::from_utf8(&bytes[36..end])
            .map_err(|_| anyhow::anyhow!("Invalid Tailscale auth key"))?;
        Self::new(pairing, key.into())
    }
}
fn words(bytes: &[u8]) -> String {
    let list = bip39::Language::English.word_list();
    (0..(bytes.len() * 8).div_ceil(11))
        .map(|i| {
            let mut n = 0usize;
            for bit in i * 11..(i + 1) * 11 {
                n = (n << 1)
                    | bytes
                        .get(bit / 8)
                        .map_or(0, |b| ((b >> (7 - bit % 8)) & 1) as usize);
            }
            list[n]
        })
        .collect::<Vec<_>>()
        .join(" ")
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> ConnectionCode {
        ConnectionCode::new(
            PairTicket::new("100.80.1.2".parse().unwrap(), crate::PORT),
            "tskey-auth-test-only".into(),
        )
        .unwrap()
    }
    #[test]
    fn qr_and_words_roundtrip_with_legacy_compatibility() {
        let code = sample();
        for input in [code.uri().unwrap(), code.phrase().unwrap().to_uppercase()] {
            let parsed = ConnectionCode::parse(&input, false).unwrap();
            assert_eq!(parsed.auth_key, code.auth_key);
            assert_eq!(parsed.pairing.secret, code.pairing.secret);
            assert!(PairTicket::parse(&parsed.pairing.uri().unwrap(), false).is_ok());
        }
        assert!(
            ConnectionCode::parse(&code.pairing.phrase().unwrap(), false)
                .unwrap()
                .auth_key
                .is_none()
        );
        let pixels = image::load_from_memory(&code.qr_png().unwrap())
            .unwrap()
            .to_luma8();
        let mut scanner = quircs::Quirc::default();
        let decoded = scanner
            .identify(
                pixels.width() as usize,
                pixels.height() as usize,
                pixels.as_raw(),
            )
            .next()
            .unwrap()
            .unwrap()
            .decode()
            .unwrap();
        assert_eq!(
            ConnectionCode::parse(std::str::from_utf8(&decoded.payload).unwrap(), false)
                .unwrap()
                .auth_key,
            code.auth_key
        );
    }
    #[test]
    fn corrupt_expired_external_and_release_loopback_codes_rejected() {
        let mut code = sample();
        let mut bytes = code.bytes().unwrap();
        bytes[40] ^= 1;
        assert!(ConnectionCode::parse(
            &format!("rtcsleeper://connect/{}", URL_SAFE_NO_PAD.encode(bytes)),
            false
        )
        .is_err());
        for ip in ["8.8.8.8", "127.0.0.1", "10.0.2.2"] {
            code.pairing.ip = ip.parse().unwrap();
            assert!(ConnectionCode::parse(&code.phrase().unwrap(), false).is_err());
        }
        code.pairing.ip = "100.80.1.2".parse().unwrap();
        code.pairing.expires = crate::now() - 1;
        assert!(ConnectionCode::parse(&code.uri().unwrap(), true).is_err());
        assert!(ConnectionCode::new(code.pairing, "tskey-client-admin-secret".into()).is_err());
    }
    #[test]
    fn variable_lengths_and_canonical_padding() {
        for n in 1..=80 {
            let mut code = sample();
            code.auth_key = Some(format!("tskey-auth-{}", "x".repeat(n)));
            let phrase = code.phrase().unwrap();
            assert_eq!(
                ConnectionCode::parse(&phrase, false).unwrap().auth_key,
                code.auth_key
            );
            assert!(ConnectionCode::parse(&(phrase + " abandon"), false).is_err());
        }
    }
}
