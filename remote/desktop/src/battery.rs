//! Read the laptop's battery and external power from the Linux power-supply class.
use serde_json::{json, Value};
use std::{fs, path::Path};

pub(super) fn read(root: &Path) -> Option<Value> {
    let mut charging = Vec::new();
    let mut external_power = Vec::new();
    let mut levels = Vec::new();
    for supply in fs::read_dir(root).ok()?.flatten() {
        let path = supply.path();
        if attribute(&path, "scope").as_deref() == Some("Device") {
            continue;
        }
        match attribute(&path, "type").as_deref() {
            Some("Battery") if number(&path, "present") != Some(0) => {
                let full = number(&path, "energy_full").filter(|full| *full > 0);
                let percent = number(&path, "capacity")
                    .filter(|percent| *percent <= 100)
                    .or_else(|| percent_from(&path, "energy_now", full))
                    .or_else(|| percent_from(&path, "charge_now", number(&path, "charge_full")));
                levels.push(percent.map(|percent| (percent, full)));
                charging.push(match attribute(&path, "status").as_deref() {
                    Some("Charging") => Some(true),
                    Some("Discharging" | "Not charging" | "Full") => Some(false),
                    _ => None,
                });
            }
            Some(kind)
                if matches!(kind, "Mains" | "Wireless" | "BrickID") || kind.starts_with("USB") =>
            {
                external_power.push(match number(&path, "online") {
                    Some(0) => Some(false),
                    Some(1 | 2) => Some(true),
                    _ => None,
                });
            }
            _ => {}
        }
    }
    if levels.is_empty() {
        return None;
    }
    let percent = levels
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .map(|levels| {
            let use_energy = levels.iter().all(|(_, full)| full.is_some());
            let (total, weight) =
                levels
                    .into_iter()
                    .fold((0_u128, 0_u128), |(sum, weight), (level, full)| {
                        let pack = if use_energy {
                            u128::from(full.unwrap_or(1))
                        } else {
                            1
                        };
                        (sum + u128::from(level) * pack, weight + pack)
                    });
            // The average remains within the input range of 0 to 100.
            ((total + weight / 2) / weight) as u8
        });
    let charging = any_active(&charging);
    let plugged_in = if charging == Some(true) {
        Some(true)
    } else {
        any_active(&external_power)
    };
    Some(json!({"percent": percent, "charging": charging, "plugged_in": plugged_in}))
}

fn attribute(path: &Path, name: &str) -> Option<String> {
    fs::read_to_string(path.join(name))
        .ok()
        .map(|value| value.trim().to_owned())
}

fn number(path: &Path, name: &str) -> Option<u64> {
    attribute(path, name)?.parse().ok()
}

fn percent_from(path: &Path, now: &str, full: Option<u64>) -> Option<u64> {
    let full = u128::from(full.filter(|full| *full > 0)?);
    let now = u128::from(number(path, now)?);
    Some(((100 * now + full / 2) / full).min(100) as u64)
}

fn any_active(reports: &[Option<bool>]) -> Option<bool> {
    if reports.contains(&Some(true)) {
        Some(true)
    } else if !reports.is_empty() && reports.iter().all(|report| *report == Some(false)) {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .join(format!("rtc-battery-{}", rtc_remote_core::random_hex(8)));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn supply(&self, name: &str, attributes: &[(&str, &str)]) {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            for (key, value) in attributes {
                fs::write(path.join(key), format!("{value}\n")).unwrap();
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn distinguishes_charging_from_charger_connection() {
        let fixture = Fixture::new();
        fixture.supply(
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "68"),
                ("status", "Charging"),
            ],
        );
        fixture.supply("AC", &[("type", "Mains"), ("online", "1")]);
        assert_eq!(
            read(&fixture.0),
            Some(json!({"percent":68,"charging":true,"plugged_in":true}))
        );

        fixture.supply("BAT0", &[("status", "Not charging")]);
        assert_eq!(
            read(&fixture.0),
            Some(json!({"percent":68,"charging":false,"plugged_in":true}))
        );

        fixture.supply("BAT0", &[("status", "Discharging")]);
        fixture.supply("AC", &[("online", "0")]);
        assert_eq!(
            read(&fixture.0),
            Some(json!({"percent":68,"charging":false,"plugged_in":false}))
        );
    }

    #[test]
    fn ignores_peripheral_and_absent_packs_and_handles_missing_readings() {
        let fixture = Fixture::new();
        fixture.supply(
            "mouse",
            &[
                ("type", "Battery"),
                ("scope", "Device"),
                ("capacity", "100"),
            ],
        );
        fixture.supply(
            "BAT1",
            &[("type", "Battery"), ("present", "0"), ("capacity", "0")],
        );
        assert_eq!(read(&fixture.0), None);
        fixture.supply("BAT0", &[("type", "Battery"), ("capacity", "119")]);
        assert_eq!(
            read(&fixture.0),
            Some(json!({"percent":null,"charging":null,"plugged_in":null}))
        );
    }

    #[test]
    fn combines_packs_by_energy_and_recognizes_usb_power() {
        let fixture = Fixture::new();
        fixture.supply(
            "BAT0",
            &[
                ("type", "Battery"),
                ("energy_now", "100"),
                ("energy_full", "100"),
                ("status", "Full"),
            ],
        );
        fixture.supply(
            "BAT1",
            &[
                ("type", "Battery"),
                ("capacity", "20"),
                ("energy_full", "300"),
                ("status", "Not charging"),
            ],
        );
        fixture.supply("USB", &[("type", "USB_PD"), ("online", "2")]);
        assert_eq!(
            read(&fixture.0),
            Some(json!({"percent":40,"charging":false,"plugged_in":true}))
        );
    }
}
