/// Format seconds like Python `utils.format_time`: truncate fractions, then use
/// `M:SS`, `H:MM:SS`, or `D:HH:MM:SS`. Days do not wrap into hours.
///
/// Non-finite input returns `0:00`; finite values outside i64 seconds saturate.
/// Negative values retain Python's modulo behavior (e.g. -1 => `23:59:59`),
/// so callers showing remaining time should pass the magnitude and add a sign.
pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "0:00".to_owned();
    }
    let seconds = seconds as i64;
    let days = seconds.div_euclid(86_400);
    let hours = seconds.rem_euclid(86_400) / 3_600;
    let minutes = seconds.rem_euclid(3_600) / 60;
    let seconds = seconds.rem_euclid(60);
    if days > 0 {
        format!("{days}:{hours:02}:{minutes:02}:{seconds:02}")
    } else if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}
