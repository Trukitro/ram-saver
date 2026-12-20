//! Fechas en hora local, en minutos desde 1970.

use crate::lang::{t, tr};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

const DAYS: [(&str, &str); 7] =
    [("dom", "Sun"), ("lun", "Mon"), ("mar", "Tue"), ("mié", "Wed"), ("jue", "Thu"), ("vie", "Fri"), ("sáb", "Sat")];
const MONTHS: [(&str, &str); 12] = [
    ("ene", "Jan"),
    ("feb", "Feb"),
    ("mar", "Mar"),
    ("abr", "Apr"),
    ("may", "May"),
    ("jun", "Jun"),
    ("jul", "Jul"),
    ("ago", "Aug"),
    ("sep", "Sep"),
    ("oct", "Oct"),
    ("nov", "Nov"),
    ("dic", "Dec"),
];

pub fn now() -> u32 {
    (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 60) as u32
}

fn local(minute: u32) -> SYSTEMTIME {
    let ticks = (minute as u64 * 60 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    unsafe {
        let (mut utc, mut out): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        FileTimeToSystemTime(&ft, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut out);
        out
    }
}

/// Minutos transcurridos del día, en hora local.
pub fn minute_of_day(minute: u32) -> u32 {
    let t = local(minute);
    t.wHour as u32 * 60 + t.wMinute as u32
}

pub fn hour(minute: u32) -> String {
    let t = local(minute);
    format!("{}:{:02}", t.wHour, t.wMinute)
}

pub fn weekday(minute: u32) -> String {
    let time = local(minute);
    let (es, en) = DAYS[time.wDayOfWeek as usize % 7];
    format!("{} {}", t(es, en), time.wDay)
}

pub fn date(minute: u32) -> String {
    let time = local(minute);
    let (es, en) = MONTHS[(time.wMonth as usize).saturating_sub(1) % 12];
    format!("{} {}", time.wDay, t(es, en))
}

/// «hoy 14:05», «ayer 9:30», «lun 14, 21:10» o «3 dic, 8:00».
pub fn moment(minute: u32) -> String {
    let now = now();
    let day = |m: u32| {
        let t = local(m);
        (t.wYear, t.wMonth, t.wDay)
    };
    if day(minute) == day(now) {
        tr!("hoy {}" => "today {}", hour(minute))
    } else if day(minute) == day(now.saturating_sub(24 * 60)) {
        tr!("ayer {}" => "yesterday {}", hour(minute))
    } else if now.saturating_sub(minute) < 6 * 24 * 60 {
        format!("{}, {}", weekday(minute), hour(minute))
    } else {
        format!("{}, {}", date(minute), hour(minute))
    }
}

/// «45 min», «3 h», «2 h 10 min».
pub fn span(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
