//! Arke decides when to say "Today" or "Yesterday". Foundation formats
//! each date or time using the user's regional settings.
use std::ffi::{CStr, c_char};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::shell::{RegionalPart, WallClock, short_time_text};
use arke_platform::unix_time::local_time;

unsafe extern "C" {
    fn arke_date(seconds: i64, part: u8, out: *mut c_char, capacity: usize) -> bool;
}

fn seconds(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => {
            let d = e.duration();
            (-i64::try_from(d.as_secs()).ok()?).checked_sub(i64::from(d.subsec_nanos() != 0))
        }
    }
}

fn regional(seconds: i64, part: Option<RegionalPart>) -> Option<String> {
    let code = match part {
        None => 0,
        Some(RegionalPart::Time) => 1,
        Some(RegionalPart::Date) => 2,
        Some(RegionalPart::MonthDay) => 3,
    };
    let mut buffer = [0u8; 256];
    // SAFETY: Foundation writes at most buffer.len() bytes during this call.
    if !unsafe { arke_date(seconds, code, buffer.as_mut_ptr().cast(), buffer.len()) } {
        return None;
    }
    Some(
        CStr::from_bytes_until_nul(&buffer)
            .ok()?
            .to_str()
            .ok()?
            .to_owned(),
    )
}

pub(in crate::platform) fn full(time: SystemTime) -> Option<String> {
    regional(seconds(time)?, None)
}

pub(in crate::platform) fn parts(time: SystemTime) -> Option<[u16; 6]> {
    let t = local_time(seconds(time)?)?;
    Some([
        t.year.try_into().ok()?,
        t.month.try_into().ok()?,
        t.day.try_into().ok()?,
        t.hour.try_into().ok()?,
        t.minute.try_into().ok()?,
        t.second.try_into().ok()?,
    ])
}

fn wall(seconds: i64) -> Option<WallClock> {
    let t = local_time(seconds)?;
    Some(WallClock {
        year: t.year.into(),
        month: t.month,
        day: t.day,
        hour: t.hour,
        minute: t.minute,
    })
}

pub(in crate::platform) fn short(time: SystemTime, now: SystemTime) -> Option<String> {
    let then = seconds(time)?;
    Some(short_time_text(wall(then)?, wall(seconds(now)?)?, |part| {
        regional(then, Some(part))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn mac_date_formats_use_local_calendar_days() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let today = short(now, now).unwrap();
        let clock = regional(seconds(now).unwrap(), Some(RegionalPart::Time)).unwrap();
        assert_eq!(today, rust_i18n::t!("time.today", time = clock));
        assert_ne!(today, full(now).unwrap());
        assert_ne!(short(now, now + Duration::from_secs(86400)).unwrap(), today);
        assert_eq!(seconds(UNIX_EPOCH - Duration::from_millis(1)), Some(-1));
    }
}
