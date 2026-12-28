//! What an item holds that was taken up with something in it
//! (`defaria_core::inventory::packed`), in words: what its tooltip says,
//! and anything else that has to tell the player before it's gone.

use super::{
    fluid::{fluid_name, format_fluid},
    format::{format_energy, format_weight},
};
use defaria_core::{content::Content, inventory::packed::About};

const SIDES: &str = "Its sides are set with a wrench";

/// What's in it, a line each: how many items and what it all weighs, then
/// each kind of item, those in containers inside it too, at most `kinds` of
/// them, and its fluids and charge.
pub fn contents_lines(content: &Content, about: &About, kinds: usize) -> Vec<String> {
    if about.is_bare() {
        let what = match about.working {
            true => Some("Partway through its work"),
            false => (!about.is_only_sides()).then_some("Holds something of its own"),
        };
        let sides = about.sides.then_some(SIDES);
        return what.into_iter().chain(sides).map(str::to_owned).collect();
    }
    let weight = format_weight(about.weight);
    let mut lines = vec![match about.count() {
        0 if about.items.is_empty() && about.unknown => "Holds something".to_owned(),
        0 => format!("What it holds weighs {weight}"),
        1 => format!("Holds 1 item, {weight} in weight"),
        count => format!("Holds {count} items, {weight} in weight"),
    }];
    for inside in about.items.iter().take(kinds) {
        let name = (inside.missing.clone())
            .or_else(|| content.item_full_name(inside.item))
            .unwrap_or_default();
        lines.push(format!("  {} {name}", inside.count));
    }
    match about.items.len().saturating_sub(kinds) {
        0 => {}
        1 => lines.push("  and 1 more kind".to_owned()),
        more => lines.push(format!("  and {more} more kinds")),
    }
    for (fluid, amount) in &about.fluids {
        let name = fluid_name(content, fluid);
        lines.push(format!("  {} of {name}", format_fluid(*amount)));
    }
    if about.energy > 0 {
        lines.push(format!("  {} of charge", format_energy(about.energy)));
    }
    if about.working {
        lines.push("  something partway through being made".to_owned());
    }
    if about.unknown {
        lines.push("  what a mod that isn't loaded kept in it".to_owned());
    }
    if about.sides {
        lines.push(SIDES.to_owned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, inventory::packed::Inside};

    /// Everything's told of, or how much isn't.
    #[test]
    fn contents_are_listed_with_how_many_more() {
        let content = fixture();
        let inside = |id: &str, count| Inside {
            item: content.default_item(id).unwrap(),
            missing: None,
            count,
        };
        let about = About {
            weight: 123.4,
            levels: 1,
            items: vec![
                inside("fixture:stone", 40),
                inside("fixture:glass", 2),
                inside("fixture:crate", 1),
            ],
            fluids: vec![("fixture:water".into(), 1500)],
            energy: 2500,
            working: true,
            sides: true,
            own: true,
            unknown: true,
        };
        assert_eq!(
            contents_lines(content, &about, 2),
            [
                "Holds 43 items, 123 in weight",
                "  40 Stone",
                "  2 Glass",
                "  and 1 more kind",
                "  1,500 L of Water",
                "  2.5 kJ of charge",
                "  something partway through being made",
                "  what a mod that isn't loaded kept in it",
                "Its sides are set with a wrench",
            ]
        );
        assert_eq!(contents_lines(content, &about, 3).len(), 9);
        let sides = About {
            sides: true,
            ..About::default()
        };
        assert_eq!(
            contents_lines(content, &sides, 3),
            ["Its sides are set with a wrench"]
        );
        let working = About {
            working: true,
            ..About::default()
        };
        assert_eq!(
            contents_lines(content, &working, 3),
            ["Partway through its work"]
        );
        // Its sides hide nothing else.
        for (what, line) in [
            (working, "Partway through its work"),
            (
                About {
                    own: true,
                    ..About::default()
                },
                "Holds something of its own",
            ),
        ] {
            let both = About {
                sides: true,
                ..what
            };
            assert_eq!(contents_lines(content, &both, 3), [line, SIDES]);
        }
        assert_eq!(
            contents_lines(content, &About::default(), 3),
            ["Holds something of its own"]
        );
        let unknown = About {
            unknown: true,
            ..About::default()
        };
        assert_eq!(
            contents_lines(content, &unknown, 3),
            [
                "Holds something",
                "  what a mod that isn't loaded kept in it"
            ]
        );
    }
}
