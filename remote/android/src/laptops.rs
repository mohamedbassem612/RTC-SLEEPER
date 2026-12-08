use rtc_remote_core::{device_id, Session};

/// The laptop's Tailcat address is secret, so screens show a short device id instead.
pub(crate) fn laptop_label(session: &Session) -> String {
    format!("Laptop · {}", &device_id(session)[..8])
}

pub(crate) fn same_laptop(a: &Session, b: &Session) -> bool {
    a.address == b.address && a.port == b.port
}

pub(crate) fn cache_filename(session: &Session) -> String {
    format!(
        "phone-cache-{}-{}-{}.json",
        session.address,
        session.port,
        device_id(session)
    )
}

/// The first entry is the selected laptop. Older app versions stored one session directly.
pub(crate) fn decode(saved: &str) -> (Vec<Session>, bool) {
    if let Ok(laptops) = serde_json::from_str(saved) {
        (laptops, false)
    } else if let Ok(session) = serde_json::from_str(saved) {
        (vec![session], true)
    } else {
        (Vec::new(), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laptop(port: u16, token: &str) -> Session {
        Session {
            address: "100.64.1.2".into(),
            port,
            device: "Android".into(),
            token: token.into(),
            peer_key: String::new(),
        }
    }

    #[test]
    fn legacy_pairing_and_selected_laptop_round_trip() {
        let first = laptop(48188, "first");
        let second = laptop(48189, "second");
        let (mut laptops, legacy) = decode(&serde_json::to_string(&first).unwrap());
        assert!(legacy);
        assert_eq!(laptops[0].token, first.token);
        laptops.insert(0, second.clone());
        let (restored, legacy) = decode(&serde_json::to_string(&laptops).unwrap());
        assert!(!legacy);
        assert!(same_laptop(&restored[0], &second));
        assert!(same_laptop(&restored[1], &first));
        assert_ne!(cache_filename(&restored[0]), cache_filename(&restored[1]));
    }
}
