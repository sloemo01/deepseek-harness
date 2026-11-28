//! Gregorian calendar arithmetic shared by instant, Cron, and RRULE evaluation.

pub const DAY_MS: i64 = 86_400_000;

pub fn leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days from civil epoch conversion (Howard Hinnant), 1970-01-01 = 0.
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (i32::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i32::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + i64::from(doe) - 719_468
}

/// Inverse of [`days_from_civil`].
pub fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year as i32, month as u8, day as u8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if month == 0 || month > 12 || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub fn from_days(days: i64) -> Self {
        let (year, month, day) = civil_from_days(days);
        Self { year, month, day }
    }

    pub fn days(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    pub fn add_days(self, count: i64) -> Self {
        Self::from_days(self.days() + count)
    }

    /// Temporal-compatible calendar month addition with constrained overflow.
    pub fn add_months(self, count: i64) -> Self {
        let total = i64::from(self.year) * 12 + i64::from(self.month - 1) + count;
        let year = total.div_euclid(12) as i32;
        let month = total.rem_euclid(12) as u8 + 1;
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }
    }

    pub fn with_day(self, day: u8) -> Self {
        Self::new(self.year, self.month, day).expect("day 1 is valid in every month")
    }

    /// ISO weekday, Monday = 1 through Sunday = 7.
    pub fn iso_weekday(self) -> u8 {
        ((self.days() + 3).rem_euclid(7) + 1) as u8
    }

    /// JavaScript/cron weekday, Sunday = 0 through Saturday = 6.
    pub fn cron_weekday(self) -> u8 {
        (self.iso_weekday() % 7) as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
}

impl DateTime {
    /// Treat these fields as UTC-shaped wall time and return epoch milliseconds.
    pub fn wall_epoch_ms(self) -> i64 {
        self.date.days() * DAY_MS
            + i64::from(self.hour) * 3_600_000
            + i64::from(self.minute) * 60_000
            + i64::from(self.second) * 1_000
            + i64::from(self.millisecond)
    }

    pub fn from_wall_epoch_ms(epoch: i64) -> Option<Self> {
        if epoch < i64::MIN + DAY_MS || epoch > i64::MAX - DAY_MS {
            return None;
        }
        let days = epoch.div_euclid(DAY_MS);
        let within = epoch.rem_euclid(DAY_MS);
        let date = Date::from_days(days);
        Some(Self {
            date,
            hour: (within / 3_600_000) as u8,
            minute: ((within % 3_600_000) / 60_000) as u8,
            second: ((within % 60_000) / 1_000) as u8,
            millisecond: (within % 1_000) as u16,
        })
    }
}

pub fn format_utc_instant(epoch: i64) -> Option<String> {
    let time = DateTime::from_wall_epoch_ms(epoch)?;
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        time.date.year,
        time.date.month,
        time.date.day,
        time.hour,
        time.minute,
        time.second,
        time.millisecond
    ))
}

pub fn format_basic_wall(epoch: i64) -> Option<String> {
    let time = DateTime::from_wall_epoch_ms(epoch)?;
    Some(format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}",
        time.date.year, time.date.month, time.date.day, time.hour, time.minute, time.second
    ))
}
