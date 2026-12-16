//! Human-readable size formatting shared by the CLI and the TUI.

/// Format a byte count as a human-readable size (e.g. `1.50 MiB`).
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// Format a signed byte count with an explicit `+`/`-` sign.
pub fn human_signed(bytes: i64) -> String {
    if bytes > 0 {
        format!("+{}", human(bytes as u64))
    } else if bytes < 0 {
        format!("-{}", human(bytes.unsigned_abs()))
    } else {
        "0 B".to_string()
    }
}
