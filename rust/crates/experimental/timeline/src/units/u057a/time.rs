//! Small wall-clock helpers shared by checkpoint export and UI code.

pub fn iso_timestamp(ms: f64) -> String {
    let seconds = (ms / 1000.0).floor() as i64;
    let millis = (ms - seconds as f64 * 1000.0).round() as i64;
    let dt = chrono::DateTime::from_timestamp(seconds, millis.max(0) as u32 * 1_000_000)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch exists"));
    dt.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}
