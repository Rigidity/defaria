//! The rules a player plays by, as content: `players/<name>.json5` (see
//! "Players" in `docs/modding.md`), which a planet names. Everything reads
//! them through [`Content::player_rules`](super::Content::player_rules).

use std::collections::BTreeMap;

use bevy::{color::Color, math::Vec3};

pub use super::schema::{
    FallDef as FallRules, HandBoxDef as HandBox, HandLookDef as HandLook, JumpDef as JumpRules,
    PickupDef as PickupRules, PlayerDef as PlayerRules, WearSlotDef as WearSlot,
};
use super::{
    Content,
    bake::{check_amount, check_interval, hex_color},
    check_namespace, qualify,
    schema::{HandDef, PlayerHealthDef},
    stat::bake_warns,
};
use crate::feel::FEEL;

/// The furthest a player may reach, in blocks: every frame looks for what's
/// under the crosshair a block at a time that far.
pub const MAX_REACH: f32 = 32.0;

/// The lowest and highest a player may jump, in blocks, and the shortest
/// and longest a jump may take to its top, in seconds. The lowest still
/// leaves enough gravity, from the shortest, to fall about as usual.
pub const JUMP_HEIGHT: (f32, f32) = (0.1, 32.0);
pub const JUMP_RISE: (f32, f32) = (0.1, 3.0);

/// What makes a player's jump go as high, in as long, as their rules say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Launch {
    /// The jump's speed straight up as it starts, in blocks a second.
    pub speed: f64,
    /// How fast they're pulled down, in blocks a second a second, from
    /// rest: in a jump, and in every fall.
    pub gravity: f64,
}

impl JumpRules {
    /// The speed and gravity that make a jump peak at `height` after
    /// `rise` seconds, where the planet's gravity is 1.
    ///
    /// A fall levels off at a top speed (`MoveTuning::terminal_speed`,
    /// `T`), which slows a jump on its way up too: its speed `v` changes by
    /// `−g(1 + v/T)` a second. Solved for a start at `uT`, it peaks after
    /// `T/g · ln(1 + u)` seconds, `T²/g · (u − ln(1 + u))` up. Dividing out
    /// `g` leaves `u = (1 + r) ln(1 + u)`, where `r = height / (T · rise)`.
    pub fn launch(&self) -> Launch {
        let top = FEEL.moving.terminal_speed;
        let (height, rise) = (f64::from(self.height), f64::from(self.rise));
        let r = height / (top * rise);
        // Newton's method, from what it is with no top speed.
        let mut u = 2.0 * r;
        for _ in 0..8 {
            u -= (u - (1.0 + r) * u.ln_1p()) / (1.0 - (1.0 + r) / (1.0 + u));
        }
        Launch {
            speed: top * u,
            gravity: top * u.ln_1p() / rise,
        }
    }
}

/// How far a hand's boxes may go from its grip, in pixels of an item it
/// holds: far enough for a hand and an arm, near enough that they stay
/// inside the player's body.
pub const HAND_ROOM: (Vec3, Vec3) = (Vec3::splat(-5.0), Vec3::new(5.0, 5.0, 32.0));

/// A player's where there's no planet to say: alive, and able to do
/// nothing but fall and hop.
pub(super) static NO_PLANET: PlayerRules = PlayerRules {
    health: PlayerHealthDef {
        max: 1.0,
        regen: None,
        flash: None,
        warns: None,
    },
    max_weight: 0.0,
    reach: 0.0,
    jump: JumpRules {
        height: 1.0,
        rise: 0.3,
    },
    step_hop: None,
    jump_buffer: 0.,
    pickup: None,
    hand: HandDef {
        damage: 0.0,
        interval: 1.0,
        look: None,
    },
    fall: None,
    wears: BTreeMap::new(),
    lays: None,
};

/// The id of the block a player's `lays` names, in a file of mod
/// `namespace`'s: one that holds an item.
pub(super) fn laid_block(lays: &str, namespace: &str, content: &Content) -> Result<String, String> {
    let id = qualify(lays, namespace)?;
    let block = (content.block(&id)).ok_or_else(|| format!("no block `{id}`"))?;
    if !block.laid_item {
        return Err(format!("`{id}` holds no item: it has no `laid_item`"));
    }
    Ok(id)
}

/// Checks a player's numbers.
pub(super) fn check_player(def: &PlayerRules) -> Result<(), String> {
    let max = def.health.max;
    if !(max.is_finite() && max > 0.0) {
        return Err(format!("`health.max` must be more than 0, not {max}"));
    }
    if let Some(regen) = def.health.regen {
        check_amount("health.regen.delay", regen.delay)?;
        check_amount("health.regen.rate", regen.rate)?;
    }
    if let Some(flash) = &def.health.flash {
        hex_color("health.flash", flash)?;
    }
    if let Some(warns) = &def.health.warns {
        bake_warns("health.warns", warns, max)?;
    }
    check_amount("max_weight", def.max_weight)?;
    if !(def.reach > 0.0 && def.reach <= MAX_REACH) {
        return Err(format!(
            "`reach` must be over 0, to {MAX_REACH} blocks, not {}",
            def.reach
        ));
    }
    let (lowest, highest) = JUMP_HEIGHT;
    if !(lowest..=highest).contains(&def.jump.height) {
        return Err(format!(
            "`jump.height` must be from {lowest} to {highest} blocks, not {}",
            def.jump.height
        ));
    }
    let (shortest, longest) = JUMP_RISE;
    if !(shortest..=longest).contains(&def.jump.rise) {
        return Err(format!(
            "`jump.rise` must be from {shortest} to {longest} seconds, not {}",
            def.jump.rise
        ));
    }
    if def
        .step_hop
        .is_some_and(|height| !(height > 1. && height <= 1.5))
    {
        return Err("`step_hop` must be above 1 through 1.5 blocks".into());
    }
    if !(0.0..=0.5).contains(&def.jump_buffer) {
        return Err("`jump_buffer` must be 0 through 0.5 seconds".into());
    }
    if let Some(pickup) = def.pickup {
        if !(pickup.reach > 0.0 && pickup.reach <= MAX_REACH) {
            return Err(format!(
                "`pickup.reach` must be over 0, to {MAX_REACH} blocks, not {}",
                pickup.reach
            ));
        }
        check_amount("pickup.delay", pickup.delay)?;
    }
    check_amount("hand.damage", def.hand.damage)?;
    check_interval("hand.interval", def.hand.interval)?;
    if let Some(look) = &def.hand.look {
        for (part, boxes) in [("hand", &look.hand), ("arm", &look.arm)] {
            for (i, piece) in boxes.iter().enumerate() {
                check_hand_box(&format!("hand.look.{part}[{i}]"), piece)?;
            }
        }
    }
    for slot in def.wears.keys() {
        check_namespace(slot).map_err(|error| format!("`wears.{slot}`: {error}"))?;
    }
    if let Some(fall) = &def.fall {
        if !(fall.safe.is_finite() && fall.safe >= 0.0) {
            return Err(format!("`fall.safe` must be 0 or more, not {}", fall.safe));
        }
        check_amount("fall.damage", fall.damage)?;
        if !(0.0..=1.0).contains(&fall.fluid) {
            return Err(format!(
                "`fall.fluid` must be from 0 to 1, a share of the body, not {}",
                fall.fluid
            ));
        }
    }
    Ok(())
}

/// Checks a box of a hand's `look`, called `field`.
fn check_hand_box(field: &str, piece: &HandBox) -> Result<(), String> {
    hex_color(&format!("{field}.color"), &piece.color)?;
    let (from, to) = (Vec3::from(piece.from), Vec3::from(piece.to));
    if !from.cmplt(to).all() {
        return Err(format!("`{field}`: `to` must be more than `from` each way"));
    }
    let (least, most) = HAND_ROOM;
    if !(from.cmpge(least).all() && to.cmple(most).all()) {
        return Err(format!(
            "`{field}` must be within {least} to {most}, not {from} to {to}"
        ));
    }
    Ok(())
}

impl HandBox {
    /// Its colour. (Checked as it loaded.)
    pub fn color(&self) -> Color {
        hex_color("color", &self.color).unwrap_or(Color::WHITE)
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::RunSystemOnce, math::DVec3, prelude::*};

    use super::{FEEL, JUMP_HEIGHT, JUMP_RISE, JumpRules, Launch};
    use crate::{
        block_edit::{crosshair_target, fluid_target, solid_target},
        content::{Content, block, fixture},
        dropped_item::targeted_item,
        mining::{hit_damage, interval},
        stats::{HEALTH, Stats},
        testing::{HAND_DAMAGE, HAND_INTERVAL, MAX_HEALTH, MAX_WEIGHT, test_content, test_mods},
        world::{Chunk, Voxels},
    };

    /// The fixture's content, its player patched with `patch`.
    fn with_player(patch: &str) -> Content {
        test_content(&[("patches/fixture/players/human.json5", patch)])
    }

    /// The fixture's player has the numbers the engine had before they
    /// were data.
    #[test]
    fn the_players_numbers_are_data() {
        let rules = fixture().player_rules();
        assert_eq!(rules.health.max, MAX_HEALTH);
        let regen = rules.health.regen.unwrap();
        assert_eq!((regen.delay, regen.rate), (8.0, 1.0));
        assert_eq!((rules.max_weight, rules.reach), (MAX_WEIGHT, 8.0));
        let launch = rules.jump.launch();
        assert!((launch.speed - 8.773).abs() < 1e-3, "{launch:?}");
        assert!((launch.gravity - 27.0).abs() < 1e-2, "{launch:?}");
        assert_eq!(
            (rules.hand.damage, rules.hand.interval),
            (HAND_DAMAGE, HAND_INTERVAL)
        );
        let fall = rules.fall.as_ref().unwrap();
        assert_eq!((fall.safe, fall.damage, fall.fluid), (5.0, 3.0, 0.25));
        assert_eq!(fall.death, "{player} hit the ground too hard");
    }

    /// A jump's speed and gravity take it to its height in its time, by the
    /// same sums the step moves by, at the ends of what's allowed too.
    #[test]
    fn a_jump_launches_to_its_height_in_its_time() {
        let top = FEEL.moving.terminal_speed;
        for (height, rise) in [
            (1.3, 0.3),
            (2.25, 0.34),
            (JUMP_HEIGHT.0, JUMP_RISE.0),
            (JUMP_HEIGHT.0, JUMP_RISE.1),
            (JUMP_HEIGHT.1, JUMP_RISE.0),
            (JUMP_HEIGHT.1, JUMP_RISE.1),
        ] {
            let Launch { speed, gravity } = JumpRules { height, rise }.launch();
            // Velocity decays toward −top at `gravity / top` a second.
            let decay = gravity / top;
            let left = (-decay * f64::from(rise)).exp();
            let velocity = (speed + top) * left - top;
            let up = (speed + top) * (1.0 - left) / decay - top * f64::from(rise);
            assert!(velocity.abs() < 1e-6, "{height} in {rise}: {velocity}");
            let height = f64::from(height);
            assert!(
                (up - height).abs() < 1e-6 * height.max(1.0),
                "{height} in {rise}: {up}"
            );
        }
    }

    /// Another player's health, and a save from when it was higher, kept
    /// within it.
    #[test]
    fn health_goes_by_the_player() {
        let content = with_player("{ health: { max: 40 } }");
        assert_eq!(Stats::new(&content).health(), 40.0);
        let saved = [(HEALTH.to_string(), 90.0)].into();
        let health = Stats::with_values(&saved, &content).health_stat();
        assert_eq!((health.value, health.max), (40.0, 40.0));
    }

    /// What the screen flashes as another player's hurt, and when their
    /// health warns them, checked as the content loads.
    #[test]
    fn a_player_says_how_being_hurt_looks() {
        let content = with_player("{ health: { flash: null, warns: null } }");
        assert_eq!((content.hurt_flash(), content.health_warns()), (None, None));
        let content = with_player(r##"{ health: { flash: "#00ff00", warns: { below: 30 } } }"##);
        assert_eq!(
            content.hurt_flash(),
            Some(bevy::color::Srgba::rgb(0.0, 1.0, 0.0).into())
        );
        let warns = content.health_warns().unwrap();
        assert_eq!(
            (warns.below, warns.above, warns.flash),
            (Some(30.0), None, None)
        );
        for (health, error) in [
            (
                r#"{ flash: "red" }"#,
                "`health.flash`: `red` isn't a hex color",
            ),
            (
                "{ warns: { below: 200 } }",
                "`health.warns.below` must be more than 0, to `max`, not 200",
            ),
        ] {
            let patch = format!("{{ health: {health} }}");
            let content = Content::from_mods(test_mods(&[(
                "patches/fixture/players/human.json5",
                &patch,
            )]));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{:#?}",
                content.errors
            );
        }
    }

    /// Another player's bare hand: what it does to what needs no tool, and
    /// how often it and a tool that doesn't say hit.
    #[test]
    fn hands_go_by_the_player() {
        let content = test_content(&[
            (
                "patches/fixture/players/human.json5",
                "{ hand: { damage: 0.5, interval: 1 } }",
            ),
            (
                "items/slow.json5",
                r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 1 } }"#,
            ),
            (
                "items/quick.json5",
                r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 1, interval: 0.5 } }"#,
            ),
        ]);
        let leaves = content.default_state("fixture:leaves").unwrap();
        assert_eq!(hit_damage(&content, leaves, None, 1.0), Ok(0.5));
        assert_eq!(hit_damage(&content, leaves, None, 0.5), Ok(0.25));
        let every = |item| interval(&content, content.default_item(item), false);
        assert_eq!(interval(&content, None, false), 1.0);
        assert_eq!((every("test:slow"), every("test:quick")), (1.0, 0.5));
    }

    /// What a player sees of their hand: the boxes a mod gives it, checked
    /// as they load, or none.
    #[test]
    fn a_players_hand_looks_as_the_mod_says() {
        let boxes = |boxes: &str| format!("{{ hand: {{ look: {{ hand: [{boxes}] }} }} }}");
        let content = with_player(&boxes(
            r##"{ from: [-1, -1, -1], to: [1, 2, 3], color: "#00ff00" }"##,
        ));
        let look = content.player_rules().hand.look.as_ref().unwrap();
        assert_eq!(look.hand[0].to, [1.0, 2.0, 3.0]);
        assert_eq!(
            look.hand[0].color(),
            bevy::color::Srgba::rgb(0.0, 1.0, 0.0).into()
        );
        let content = with_player("{ hand: { look: null } }");
        assert!(content.player_rules().hand.look.is_none());
        for (piece, error) in [
            (
                r##"{ from: [0, 0, 0], to: [1, 0, 1], color: "#ffffff" }"##,
                "`hand.look.hand[0]`: `to` must be more than `from` each way",
            ),
            (
                r##"{ from: [0, 0, 0], to: [1, 1, 33], color: "#ffffff" }"##,
                "`hand.look.hand[0]` must be within [-5, -5, -5] to [5, 5, 32], not [0, 0, 0] to [1, 1, 33]",
            ),
            (
                r#"{ from: [0, 0, 0], to: [1, 1, 1], color: "skin" }"#,
                "`hand.look.hand[0].color`: `skin` isn't a hex color",
            ),
        ] {
            let content = Content::from_mods(test_mods(&[(
                "patches/fixture/players/human.json5",
                &boxes(piece),
            )]));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{:#?}",
                content.errors
            );
        }
    }

    /// What's under the crosshair, whichever way it's looked for, a block or
    /// an item lying about, is within the player's reach.
    #[test]
    fn aiming_goes_by_the_players_reach() {
        for (reach, reached) in [("3", false), ("8", true)] {
            let content = with_player(&format!("{{ reach: {reach} }}"));
            let mut app = crate::testing::chunk_app(content, std::time::Duration::ZERO);
            let mut chunk = Chunk::default();
            chunk.set(5, 5, 5, block("stone"));
            crate::testing::insert_chunk(&mut app, IVec3::ZERO, chunk);
            // 5 blocks from the stone's near face.
            let eyes = Transform::from_xyz(5.5, 5.5, 11.0)
                .looking_to(Vec3::NEG_Z, Vec3::Y)
                .into();
            let hits = app
                .world_mut()
                .run_system_once(move |content: Res<Content>, voxels: Voxels| {
                    [crosshair_target, solid_target, fluid_target]
                        .map(|target| target(&eyes, &content, &voxels).is_some())
                })
                .unwrap();
            assert_eq!(hits, [reached; 3], "a reach of {reach}");
            let content = app.world().resource::<Content>();
            let item = targeted_item(content, &eyes, None, [((), DVec3::new(5.5, 5.4, 6.0))]);
            assert_eq!(item.is_some(), reached, "an item, at a reach of {reach}");
        }
    }

    /// A player whose falls don't say how they kill is said to have died.
    #[test]
    fn a_fall_that_says_nothing_says_they_died() {
        let content = test_content(&[(
            "players/moth.json5",
            "{ health: { max: 5 }, max_weight: 10, reach: 4, jump: { height: 1, rise: 0.3 },
               hand: { damage: 0.1, interval: 1 }, fall: { safe: 50, damage: 1, fluid: 0 } }",
        )]);
        let moth = &content.players["test:moth"];
        assert_eq!(moth.fall.as_ref().unwrap().death, "{player} died");
        assert!(moth.health.regen.is_none());
    }

    /// With no planet there's a player still, alive, who can do nothing.
    #[test]
    fn without_a_planet_a_player_is_alive() {
        let content = Content::from_mods(Vec::new());
        assert!(!Stats::new(&content).is_dead());
        assert_eq!(content.player_rules().reach, 0.0);
    }

    #[test]
    fn a_players_numbers_are_checked() {
        for (patch, error) in [
            (
                "{ health: { max: 0 } }",
                "`health.max` must be more than 0, not 0",
            ),
            (
                "{ health: { regen: { rate: -1 } } }",
                "`health.regen.rate` must be a number of at least 0, not -1",
            ),
            (
                "{ health: { regen: { delay: -1 } } }",
                "`health.regen.delay` must be a number of at least 0, not -1",
            ),
            (
                "{ max_weight: -5 }",
                "`max_weight` must be a number of at least 0, not -5",
            ),
            (
                "{ reach: 0 }",
                "`reach` must be over 0, to 32 blocks, not 0",
            ),
            (
                "{ reach: 33 }",
                "`reach` must be over 0, to 32 blocks, not 33",
            ),
            (
                "{ jump: { height: 0 } }",
                "`jump.height` must be from 0.1 to 32 blocks, not 0",
            ),
            (
                "{ jump: { height: 33 } }",
                "`jump.height` must be from 0.1 to 32 blocks, not 33",
            ),
            (
                "{ jump: { rise: 3.5 } }",
                "`jump.rise` must be from 0.1 to 3 seconds, not 3.5",
            ),
            (
                "{ jump: { rise: 0.05 } }",
                "`jump.rise` must be from 0.1 to 3 seconds, not 0.05",
            ),
            (
                "{ pickup: { reach: 0, delay: 1 } }",
                "`pickup.reach` must be over 0, to 32 blocks, not 0",
            ),
            (
                "{ pickup: { reach: 1, delay: -1 } }",
                "`pickup.delay` must be a number of at least 0, not -1",
            ),
            (
                "{ hand: { damage: -0.1 } }",
                "`hand.damage` must be a number of at least 0, not -0.1",
            ),
            (
                "{ hand: { interval: 0 } }",
                "`hand.interval` must be 0.05 to 5 seconds, not 0",
            ),
            (
                "{ fall: { safe: -1 } }",
                "`fall.safe` must be 0 or more, not -1",
            ),
            (
                "{ fall: { damage: -1 } }",
                "`fall.damage` must be a number of at least 0, not -1",
            ),
            (
                "{ fall: { fluid: -1 } }",
                "`fall.fluid` must be from 0 to 1, a share of the body, not -1",
            ),
            (
                "{ fall: { fluid: 1.5 } }",
                "`fall.fluid` must be from 0 to 1, a share of the body, not 1.5",
            ),
        ] {
            let content =
                Content::from_mods(test_mods(&[("patches/fixture/players/human.json5", patch)]));
            assert!(
                content.errors.iter().any(|e| e.ends_with(error)),
                "{patch}: {:#?}",
                content.errors
            );
            assert!(!content.players.contains_key("fixture:human"));
        }
    }
}
