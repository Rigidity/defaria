//! Amounts in words, as every screen writes them.

/// A weight for people, on the game's scale (unitless: a block of stone
/// weighs 2): a tenth under 10, whole numbers from there.
pub fn format_weight(weight: f32) -> String {
    // An empty sum is -0.0, which would read "-0"; adding 0.0 makes it
    // 0.0 (`max` may keep either zero).
    let weight = weight.max(0.0) + 0.0;
    if weight < 10.0 {
        let text = format!("{weight:.1}");
        text.trim_end_matches(".0").to_string()
    } else {
        format!("{}", weight.round())
    }
}

/// Two weights, `over` more than `under`, to be read side by side: to a
/// hundredth, where [`format_weight`] could have what's too heavy seem to
/// fit, or with as many more digits as it takes to tell them apart.
pub fn format_weights_apart(over: f32, under: f32) -> (String, String) {
    let precise = |weight: f32, digits: usize| {
        let text = format!("{:.digits$}", weight.max(0.0) + 0.0);
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let to = |digits| (precise(over, digits), precise(under, digits));
    (2..=6)
        .map(to)
        .find(|(over, under)| over != under)
        .unwrap_or_else(|| to(6))
}

/// Seconds, for people: tenths under ten.
pub fn format_seconds(seconds: f32) -> String {
    if seconds < 10.0 {
        let text = format!("{seconds:.1}");
        format!("{} s", text.trim_end_matches(".0"))
    } else {
        format!("{} s", seconds.round())
    }
}

/// How many there are, where that's up to chance: "2", "1-3", "up to 3".
pub fn format_range(least: u32, most: u32) -> String {
    match least {
        _ if least == most => most.to_string(),
        0 => format!("up to {most}"),
        _ => format!("{least}-{most}"),
    }
}

/// How much energy, for people: joules, kilojoules or megajoules.
pub fn format_energy(joules: u64) -> String {
    in_thousands(joules, "J")
}

/// Power for people: 680 W, 1.5 kW.
pub fn format_power(watts: u64) -> String {
    in_thousands(watts, "W")
}

fn in_thousands(amount: u64, unit: &str) -> String {
    let short = |value: f64, prefix: &str| {
        let text = format!("{value:.1}");
        format!("{} {prefix}{unit}", text.trim_end_matches(".0"))
    };
    match amount {
        0..1000 => format!("{amount} {unit}"),
        1000..1_000_000 => short(amount as f64 / 1000.0, "k"),
        _ => short(amount as f64 / 1_000_000.0, "M"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_and_ranges_read_briefly() {
        for (seconds, reads) in [
            (0.5, "0.5 s"),
            (3.0, "3 s"),
            (9.94, "9.9 s"),
            (12.3, "12 s"),
        ] {
            assert_eq!(format_seconds(seconds), reads);
        }
        for (least, most, reads) in [(2, 2, "2"), (0, 3, "up to 3"), (1, 3, "1-3")] {
            assert_eq!(format_range(least, most), reads);
        }
    }

    /// Neither is rounded so that what's too heavy seems to fit, and they
    /// never read the same.
    #[test]
    fn weights_side_by_side_read_apart() {
        for (over, under, reads) in [
            (43.0, 19.0, ("43", "19")),
            (3.0, 1.99, ("3", "1.99")),
            (2.0, 1.99, ("2", "1.99")),
            (0.8, 0.79, ("0.8", "0.79")),
            (0.8, 0.0, ("0.8", "0")),
            (0.004, 0.0, ("0.004", "0")),
            (21.0, 19.6, ("21", "19.6")),
            (12.4, 12.0, ("12.4", "12")),
            (43.0, 42.996, ("43", "42.996")),
            // With the little that `Inventory::spare_weight` adds.
            (500.0, 497.0005, ("500", "497")),
        ] {
            let (o, u) = format_weights_apart(over, under);
            assert_eq!((o.as_str(), u.as_str()), reads, "{over} and {under}");
        }
    }
}
