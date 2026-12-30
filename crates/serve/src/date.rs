//! Dates as the database and the other servers write them. Here they are milliseconds since 1970, in UTC.

const DAY: i64 = 86_400_000;

/// The days of a date since 1970, by the civil calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = year - (month <= 2) as i64;
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    (year + era * 400 + (month <= 2) as i64, month, of_year - (153 * shifted + 2) / 5 + 1)
}

/// `YYYY-MM-DD HH:MM:SS`, like the original writes to the database.
pub fn to_db(ms: i64) -> String {
    let (year, month, day) = date(ms.div_euclid(DAY));
    let s = ms.rem_euclid(DAY) / 1000;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The form that JavaScript writes to JSON, and never takes for local time.
pub fn to_iso(ms: i64) -> String {
    format!("{}.{:03}Z", to_db(ms).replace(' ', "T"), ms.rem_euclid(1000))
}

/// Reads both forms, and plain milliseconds.
pub fn parse(text: &str) -> Option<i64> {
    if let Ok(ms) = text.parse() {
        return Some(ms);
    }
    let text = text.strip_suffix('Z').or_else(|| text.strip_suffix("+00:00")).unwrap_or(text);
    let (text, ms) = text.split_once('.').unwrap_or((text, "0"));
    let ms = format!("{ms:0<3}").get(..3)?.parse::<i64>().ok()?;
    let mut parts = text.split(['-', ' ', 'T', ':']).map(|p| p.parse::<i64>().ok());
    let mut part = || parts.next().flatten();
    let (year, month, day) = (part()?, part()?, part()?);
    if !(0..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (h, m, s) = (part().unwrap_or(0), part().unwrap_or(0), part().unwrap_or(0));
    Some(days(year, month, day) * DAY + ((h * 60 + m) * 60 + s) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        assert_eq!(to_db(0), "1970-01-01 00:00:00");
        assert_eq!(to_db(1_709_208_000_000), "2024-02-29 12:00:00");
        assert_eq!(to_iso(1_735_689_599_042), "2024-12-31T23:59:59.042Z");
        assert_eq!(parse("2024-02-29 12:00:00.5"), Some(1_709_208_000_500));
        assert_eq!(parse("2024-02-29T12:00:00.000Z"), Some(1_709_208_000_000));
        assert_eq!(parse("1735689599042"), Some(1_735_689_599_042));
        assert_eq!(parse("soon"), None);
        for day in (-800_000..800_000).step_by(37) {
            let (y, m, d) = date(day);
            assert_eq!(days(y, m, d), day);
        }
    }
}
