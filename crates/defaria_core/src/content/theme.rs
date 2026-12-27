//! The interface's colours as content: `themes/<name>.json5` (see "Themes"
//! in `docs/modding.md`). The client draws every menu and the HUD in the
//! first theme loaded.

use bevy::prelude::*;

use super::{bake::hex_color, schema::ThemeDef};

/// The most colours there may be for waypoints: as many as the panel to
/// pick one in has room for.
pub const MAX_WAYPOINT_COLORS: usize = 10;

/// A theme, baked: what each colour is for is in [`ThemeDef`].
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub panel: Color,
    pub raised: Color,
    pub sunk: Color,
    pub picked: Color,
    pub line: Color,
    pub faint_line: Color,
    pub text: Color,
    pub faint_text: Color,
    pub accent: Color,
    pub good: Color,
    pub partly: Color,
    pub bad: Color,
    pub energy: Color,
    pub fire: Color,
    pub health: Color,
    pub grave: Color,
    /// 1 to [`MAX_WAYPOINT_COLORS`].
    pub waypoints: Vec<Color>,
}

impl Default for Theme {
    /// A plain grey one, for when no mod has a theme: enough to read what
    /// went wrong by.
    fn default() -> Self {
        let grey = |level| Color::srgb_u8(level, level, level);
        let (accent, good, bad) = (
            Color::srgb_u8(230, 195, 92),
            Color::srgb_u8(134, 201, 134),
            Color::srgb_u8(224, 116, 104),
        );
        Self {
            panel: grey(22),
            raised: grey(38),
            sunk: grey(12),
            picked: grey(60),
            line: grey(122),
            faint_line: grey(80),
            text: grey(238),
            faint_text: grey(168),
            accent,
            good,
            partly: Color::srgb_u8(220, 160, 96),
            bad,
            energy: Color::srgb_u8(240, 220, 144),
            fire: Color::srgb_u8(242, 140, 38),
            health: Color::srgb_u8(224, 72, 64),
            grave: grey(153),
            waypoints: vec![bad, accent, good],
        }
    }
}

pub fn bake_theme(def: &ThemeDef) -> Result<Theme, String> {
    if !(1..=MAX_WAYPOINT_COLORS).contains(&def.waypoints.len()) {
        return Err(format!(
            "`waypoints` has {}: a theme has 1 to {MAX_WAYPOINT_COLORS}",
            def.waypoints.len()
        ));
    }
    Ok(Theme {
        panel: hex_color("panel", &def.panel)?,
        raised: hex_color("raised", &def.raised)?,
        sunk: hex_color("sunk", &def.sunk)?,
        picked: hex_color("picked", &def.picked)?,
        line: hex_color("line", &def.line)?,
        faint_line: hex_color("faint_line", &def.faint_line)?,
        text: hex_color("text", &def.text)?,
        faint_text: hex_color("faint_text", &def.faint_text)?,
        accent: hex_color("accent", &def.accent)?,
        good: hex_color("good", &def.good)?,
        partly: hex_color("partly", &def.partly)?,
        bad: hex_color("bad", &def.bad)?,
        energy: hex_color("energy", &def.energy)?,
        fire: hex_color("fire", &def.fire)?,
        health: hex_color("health", &def.health)?,
        grave: hex_color("grave", &def.grave)?,
        waypoints: (def.waypoints.iter().enumerate())
            .map(|(i, color)| {
                hex_color("waypoints", color)
                    .map_err(|_| format!("`waypoints` {}: `{color}` isn't a hex color", i + 1))
            })
            .collect::<Result<_, _>>()?,
    })
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use crate::{
        content::{Content, fixture},
        testing::test_mods,
    };

    /// The first theme loaded is the one, and another mod changes it with a
    /// patch.
    #[test]
    fn the_first_theme_is_used_and_patches_change_it() {
        let own = fixture().theme.clone().unwrap();
        let text = r##"{ accent: "#102030" }"##;
        let mods = test_mods(&[("patches/fixture/themes/theme.json5", text)]);
        let theme = Content::from_mods(mods).theme.unwrap();
        assert_eq!(theme.accent, Color::srgb_u8(0x10, 0x20, 0x30));
        assert_eq!(theme.text, own.text);
    }

    #[test]
    fn mistakes_are_reported() {
        for (change, error) in [
            (r##"{ line: "blue" }"##, "`line`: `blue`"),
            ("{ waypoints: [] }", "`waypoints` has 0"),
            (r##"{ waypoints: ["#ffffff", "red"] }"##, "`waypoints` 2"),
        ] {
            let mods = test_mods(&[("patches/fixture/themes/theme.json5", change)]);
            let content = Content::from_mods(mods);
            let errors = content.errors;
            assert!(
                errors.iter().any(|found| found.contains(error)),
                "{change}: {errors:?}"
            );
        }
    }
}
