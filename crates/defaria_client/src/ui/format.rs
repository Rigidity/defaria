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
