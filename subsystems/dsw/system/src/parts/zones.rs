//! The time zones of a new system. A part has the rules of each zone by the year, and beside them one that holds now, which
//! is as old as the part: whoever installs a system puts this year's there.

use std::time::{SystemTime, UNIX_EPOCH};

use dsw_nt::bytes::u32_at;
use dsw_nt::settings::Settings;

const ZONES: &str = r"Microsoft\Windows NT\CurrentVersion\Time Zones";
const BY_YEAR: &str = "Dynamic DST";
const RULE: &str = "TZI";

/// The year that it is in Greenwich.
pub fn this_year() -> u32 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let mut days = since.unwrap_or_default().as_secs() / 86_400;
    let mut year = 1970;
    loop {
        let is_long = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let len = if is_long { 366 } else { 365 };
        if days < len {
            return year;
        }
        days -= len;
        year += 1;
    }
}

/// Has each zone in the settings of the software follow the rule that it has in `year`.
pub fn put(software: &mut Settings, year: u32) {
    if software.at(ZONES).is_none() {
        return;
    }
    for zone in software.key(ZONES).keys.values_mut() {
        let rule = zone.at(BY_YEAR).and_then(|all| {
            let end = |name| u32_at(&all.value(name)?.1, 0);
            // Before the first of them that holds, and behind the last that.
            let (first, last) = (end("FirstEntry")?, end("LastEntry")?);
            let year = year.max(first).min(last);
            all.value(&year.to_string()).cloned()
        });
        if let Some((kind, rule)) = rule {
            zone.set(RULE, kind, rule);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::settings::BYTES;

    #[test]
    fn w_fr1_a_time_zone_follows_the_rule_of_the_year() {
        let mut software = Settings::default();
        let zones = software.key(ZONES);
        zones.key("Always").set(RULE, BYTES, vec![9]);
        let zone = zones.key("Zone");
        zone.set(RULE, BYTES, vec![0]);
        let all = zone.key(BY_YEAR);
        all.number("FirstEntry", 2006);
        all.number("LastEntry", 2007);
        all.set("2006", BYTES, vec![6]);
        all.set("2007", BYTES, vec![7]);
        for (year, rule) in [(2000, 6), (2006, 6), (2007, 7), (2030, 7)] {
            put(&mut software, year);
            let has = |zone: &str| {
                let zone = software.at(ZONES).unwrap().at(zone).unwrap();
                zone.value(RULE).unwrap().1.clone()
            };
            assert_eq!((has("Zone"), has("Always")), (vec![rule], vec![9]));
        }
        assert!((2026..2200).contains(&this_year()));
    }
}
