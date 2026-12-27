//! How a tool that heats up looks and what's said of it, baked (its
//! `tool.heat`'s `look` and `words`, see "Tools that heat up" in
//! `docs/modding.md`). The client shows it (`defaria_client::tool_heat`,
//! `defaria_client::hand`); how it heats is `HeatStats`.

use bevy::prelude::*;

use super::{
    Content,
    bake::hex_color,
    particles::{Puffs, bake_puffs, effect_ref},
    schema::{HeatLookDef, HeatWordsDef},
};

/// The most a tool may shake, next to a steady one that doesn't heat up:
/// harder, the hand would reach out of the player's body.
pub const MAX_SHAKE: f32 = 5.0;

/// How a tool that heats up looks, and what's said of it.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatLook {
    /// Its bar's colour while it warms up, once it's hot, and as it's
    /// about to overheat or has.
    pub warming: Color,
    pub hot: Color,
    pub over: Color,
    /// The heat it warns from, if it does.
    pub warn: Option<f32>,
    /// What it glows, and how much of its colour that is at its hottest.
    pub glow: Option<(Color, f32)>,
    /// How hard it shakes, cold and at its hottest, next to a steady tool
    /// that doesn't heat up.
    pub shake: [f32; 2],
    /// The effect that comes off it as it overheats, by its index in
    /// [`Content::particles`].
    pub overheats: Option<u32>,
    /// What comes off it after that, while it vents.
    pub vents: Option<Puffs>,
    pub words: HeatWordsDef,
}

impl HeatLook {
    /// How hard it shakes as hot as `heat` (0 to 1).
    pub fn shake_at(&self, heat: f32) -> f32 {
        let [cold, hottest] = self.shake;
        cold + (hottest - cold) * heat
    }
}

/// Bakes a tool's `heat.look` and `heat.words`, from mod `namespace`; the
/// particle effects it names must be loaded.
pub fn bake_look(
    def: &HeatLookDef,
    words: &HeatWordsDef,
    namespace: &str,
    content: &Content,
) -> Result<HeatLook, String> {
    let color = |name: &str, text: &Option<String>, or: Color| match text {
        Some(text) => hex_color(&format!("tool.heat.look.colors.{name}"), text),
        None => Ok(or),
    };
    let share = |field: &str, value: f32, most: f32| {
        if (0.0..=most).contains(&value) {
            Ok(value)
        } else {
            Err(format!(
                "`tool.heat.look.{field}` of {value}: it's 0 to {most}"
            ))
        }
    };
    let warming = color("warming", &def.colors.warming, Color::WHITE)?;
    let hot = color("hot", &def.colors.hot, warming)?;
    for value in def.shake {
        share("shake", value, MAX_SHAKE)?;
    }
    Ok(HeatLook {
        warming,
        hot,
        over: color("over", &def.colors.over, hot)?,
        warn: (def.warn)
            .map(|warn| share("warn", warn, 1.0))
            .transpose()?,
        glow: (def.glow.as_ref())
            .map(|glow| {
                Ok::<_, String>((
                    hex_color("tool.heat.look.glow.color", &glow.color)?,
                    share("glow.strength", glow.strength, 1.0)?,
                ))
            })
            .transpose()?,
        shake: def.shake,
        overheats: (def.overheats.as_ref())
            .map(|id| effect_ref("tool.heat.look.overheats", id, namespace, content))
            .transpose()?,
        vents: (def.vents.as_ref())
            .map(|vents| {
                bake_puffs(
                    "tool.heat.look.vents",
                    &vents.particles,
                    vents.every,
                    namespace,
                    content,
                )
            })
            .transpose()?,
        words: words.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{content::Content, testing::test_mods};

    fn load(heat: &str) -> Content {
        Content::from_mods(test_mods(&[(
            "items/saw.json5",
            &format!(
                r##"{{ texture: "fixture:moss", tool: {{ kind: "axe", damage: 1,
                     heat: {{ heating: 1, cooling: 1, vent: 1, {heat} }} }} }}"##
            ),
        )]))
    }

    fn look(content: &Content) -> &HeatLook {
        content
            .heat_look(content.default_item("test:saw").unwrap())
            .unwrap()
    }

    /// Everything about how it looks is the tool's to say, and what it
    /// leaves out is plain: a white bar, and nothing else.
    #[test]
    fn a_tool_says_how_its_heat_looks() {
        let content = load("");
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        assert_eq!(
            *look(&content),
            HeatLook {
                warming: Color::WHITE,
                hot: Color::WHITE,
                over: Color::WHITE,
                warn: None,
                glow: None,
                shake: [1.0, 1.0],
                overheats: None,
                vents: None,
                words: HeatWordsDef::default(),
            }
        );
        let content = load(
            r##"look: {
                colors: { warming: "#0000ff", hot: "#00ffff" }, warn: 0.9,
                glow: { color: "#80c0ff", strength: 0.5 }, shake: [0, 2],
                overheats: "fixture:steam", vents: { particles: "fixture:steam", every: 0.2 },
            }, words: { over: "Frozen" }"##,
        );
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        let steam = content.particle_effect("fixture:steam").unwrap();
        let look = look(&content);
        assert_eq!(look.warming, Color::srgb_u8(0, 0, 255));
        assert_eq!(
            (look.hot, look.over),
            (Color::srgb_u8(0, 255, 255), look.hot)
        );
        assert_eq!(look.warn, Some(0.9));
        assert_eq!(look.glow, Some((Color::srgb_u8(0x80, 0xc0, 0xff), 0.5)));
        assert_eq!(
            [0.0, 0.5, 1.0].map(|heat| look.shake_at(heat)),
            [0.0, 1.0, 2.0]
        );
        assert_eq!(look.overheats, Some(steam));
        assert_eq!(
            look.vents,
            Some(Puffs {
                effect: steam,
                every: 0.2
            })
        );
        assert_eq!((&*look.words.hot, &*look.words.over), ("", "Frozen"));
    }

    #[test]
    fn a_look_with_a_mistake_says_which() {
        for (look, error) in [
            (
                r#"colors: { over: "red" }"#,
                "`tool.heat.look.colors.over`: `red` isn't a hex color",
            ),
            ("warn: 1.5", "`tool.heat.look.warn` of 1.5: it's 0 to 1"),
            ("shake: [1, 6]", "`tool.heat.look.shake` of 6: it's 0 to 5"),
            (
                r##"glow: { color: "#ffffff", strength: -1 }"##,
                "`tool.heat.look.glow.strength` of -1",
            ),
            (
                r#"overheats: "mist""#,
                "`tool.heat.look.overheats`: no particle effect `test:mist`",
            ),
            (
                r#"vents: { particles: "mist", every: 1 }"#,
                "`tool.heat.look.vents.particles`: no particle effect `test:mist`",
            ),
            (
                r#"vents: { particles: "fixture:steam", every: 0 }"#,
                "`tool.heat.look.vents.every` of 0: it's 0.05 to 60 seconds",
            ),
        ] {
            let errors = load(&format!("look: {{ {look} }}")).errors.join("\n");
            assert!(errors.contains(error), "{look}: {errors}");
        }
    }
}
