//! The time zone of this computer, as Windows says it to every program.

use dsw_nt::zone::{Half, Zone};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{
    GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID,
};

fn text(units: &[u16]) -> String {
    let units = units.split(|unit| *unit == 0).next().unwrap_or_default();
    String::from_utf16_lossy(units)
}

fn half(name: &[u16], bias: i32, begins: &SYSTEMTIME) -> Half {
    let at = begins;
    Half {
        name: text(name),
        bias,
        begins: [
            at.wYear,
            at.wMonth,
            at.wDay,
            at.wHour,
            at.wMinute,
            at.wSecond,
            at.wMilliseconds,
            at.wDayOfWeek,
        ],
    }
}

/// The one that holds now. `None` where Windows says none.
pub fn now() -> Option<Zone> {
    const SUMMER: u32 = 2;
    let mut told = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: there is room for the answer.
    let which = unsafe { GetDynamicTimeZoneInformation(&mut told) };
    let key = text(&told.TimeZoneKeyName);
    if which == TIME_ZONE_ID_INVALID || key.is_empty() {
        return None;
    }
    let standard = half(&told.StandardName, told.StandardBias, &told.StandardDate);
    let daylight = half(&told.DaylightName, told.DaylightBias, &told.DaylightDate);
    let holds = if which == SUMMER {
        &daylight
    } else {
        &standard
    };
    Some(Zone {
        bias: told.Bias,
        now: told.Bias + holds.bias,
        standard,
        daylight,
        key,
        is_fixed: told.DynamicDaylightTimeDisabled,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn x_fr24_this_computer_has_a_time_zone() {
        let zone = super::now().unwrap();
        assert!((-15 * 60..=15 * 60).contains(&zone.now));
        assert!(!zone.key.is_empty());
    }
}
