//! The commands' one parser: a chat line's after its `/`, the console's,
//! and a headless scenario's (whose script parser hands these lines on).

use bevy::{math::DVec3, prelude::*};

/// A server command, parsed. See [`HELP`] for what each does.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerCommand {
    /// Set every voxel in a box (its lowest and highest corners) to a
    /// block, named as in a save (see `scene::fill_state`).
    Fill {
        min: IVec3,
        max: IVec3,
        block: String,
    },
    /// Put `amount` blocks of a fluid in a voxel.
    Pour {
        pos: IVec3,
        fluid: String,
        amount: f32,
    },
    /// Put items in a machine's slot group, or fluid in its tank.
    Put {
        pos: IVec3,
        /// The slot group or tank.
        name: String,
        /// Items, or blocks of fluid.
        amount: f32,
        /// The item or fluid, named as for `fill`.
        what: String,
    },
    /// Put an item in the player's hotbar slot (from 0) and in hand.
    Hotbar { slot: usize, item: String },
    /// Put items in the player's inventory, each holding a fluid if one's
    /// given (a fluid container's), and how many blocks of it.
    Give {
        item: String,
        count: u32,
        fluid: Option<(String, f32)>,
    },
    /// Save a box of the world (its corners, min and max) as a structure
    /// of a mod, by name.
    Structure {
        min: IVec3,
        max: IVec3,
        mod_id: String,
        name: String,
    },
    /// Put items in the world as a dropped item, the middle of the bottom
    /// of its box here.
    Drop { at: DVec3, item: String, count: u32 },
    /// Put the player's eyes here.
    Teleport(DVec3),
    /// Keep the chunks within `radius` chunks (every way) of a place
    /// loaded and running, undrawn, for as long as the server runs.
    Loader { at: DVec3, radius: i32 },
    /// Wear the tool in the player's hand by this many uses, or until it
    /// breaks.
    Wear(f32),
    /// Say the player's health, or set it (at none, they die).
    Health(Option<f32>),
    /// Say one of the player's stats (`health`, or a mod's, such as
    /// `hunger`), or set it.
    Stat { stat: String, value: Option<f32> },
    /// Say the player's open quests and how far their goals are.
    Quests,
    /// Meet every goal of one of the player's open quests (by id), so
    /// it's done.
    Quest(String),
    /// Say the clues the player has found.
    Clues,
    /// Have the player find a clue (by id), as a script can.
    Clue(String),
    /// Voxels picked for random ticks in each chunk each tick.
    RandomTicks(u32),
    /// How many times faster than their rate films evaporate.
    Evaporation(f32),
    /// Count the fluid in a box, by its corners (min, max), or the
    /// player's window.
    Fluids(Option<(IVec3, IVec3)>),
    /// Describe the network of the conduit at a voxel.
    Network(IVec3),
    /// Say the world's time, or move it on to a time of day (0 to 1).
    Time(Option<f64>),
    /// Jump ahead to a local season and day.
    Season(String, u16),
    /// Say the weather, or set how hard it rains (0 for dry) and, if
    /// given, for how many seconds.
    Weather(Option<(String, f32, Option<f64>)>),
    /// Say which planet this is and the world's others; or send a
    /// player (the one running it, or one named, or by id) to another.
    Planet(Option<(String, Option<String>)>),
    /// Save the world now.
    Save,
    /// Save the world and stop the server.
    Stop,
    /// Who's playing.
    List,
    /// What the commands are.
    Help,
    /// Say something to everyone, as the server (from the console).
    Say(String),
    /// Let a player (an online player's name, or an id) run commands.
    Op(String),
    /// Stop letting them.
    Deop(String),
    /// A command no engine command is called: one a mod's script
    /// registered (`commands.register`), if any did, with its words.
    Mod { name: String, args: Vec<String> },
}

/// The furthest a `loader` reaches, in chunks.
pub const MAX_LOADER_RADIUS: i32 = 8;
/// The most voxels a box (`fill`'s, `fluids`') may hold: 256 a side.
pub const MAX_BOX: u64 = 256 * 256 * 256;
/// The longest `weather` may set the weather for, in seconds.
pub const MAX_WEATHER_SECONDS: f64 = defaria_core::content::MAX_DAY;
/// The fastest `evaporation` may make films dry up, times their rate.
pub const MAX_EVAPORATION: f32 = 1000.0;

/// How many voxels the box between `min` and `max` (both included, `min`
/// the lowest) holds, saturating rather than overflowing.
pub fn box_volume(min: IVec3, max: IVec3) -> u64 {
    let side = |low: i32, high: i32| (high as i64 - low as i64 + 1).max(0) as u64;
    side(min.x, max.x)
        .saturating_mul(side(min.y, max.y))
        .saturating_mul(side(min.z, max.z))
}

/// What `help` says.
pub const HELP: &str = "commands: \
fill <x0 y0 z0 x1 y1 z1> <block>, \
structure <x0 y0 z0 x1 y1 z1> <mod> <name>, \
pour <x y z> <fluid> <amount>, \
put <x y z> <slot group or tank> <amount> <item or fluid>, \
hotbar <slot 1-9> <item>, \
give <item> <count> [<fluid> <amount>], wear <uses>, \
tp <x y z>, loader <x y z> <radius>, health [<amount>], stat <stat> [<amount>], quests, quest <quest>, clues, clue <clue>, \
drop <x y z> <item> [<count>], \
random-ticks <n>, evaporation <speed>, \
fluids [<x0 y0 z0 x1 y1 z1>], network <x y z>, \
time [set <midnight|sunrise|noon|sunset|HH:MM|0-1> | season <name> [day]], \
weather [clear [<seconds>] | <kind> [<strength 0-1> [<seconds>]]], \
planet [<planet> [<player>]], \
save, stop, list, say <text>, op <player>, deop <player>, help";

/// The words commands start with, for a scenario's parser to tell its
/// own lines from these.
pub const NAMES: &[&str] = &[
    "fill",
    "structure",
    "pour",
    "put",
    "hotbar",
    "give",
    "wear",
    "drop",
    "tp",
    "loader",
    "health",
    "stat",
    "quests",
    "quest",
    "clues",
    "clue",
    "random-ticks",
    "evaporation",
    "fluids",
    "network",
    "time",
    "weather",
    "planet",
    "save",
    "stop",
    "list",
    "help",
    "say",
    "op",
    "deop",
];

impl ServerCommand {
    /// Whether anyone may run it: only `list`, `help`, `quests`, `clues`, and
    /// `time`, `health` and `stat` without setting them, which change nothing and tell
    /// nothing secret. The rest are for those allowed (see `ops`).
    pub fn open_to_all(&self) -> bool {
        matches!(
            self,
            ServerCommand::List
                | ServerCommand::Help
                | ServerCommand::Time(None)
                | ServerCommand::Weather(None)
                | ServerCommand::Planet(None)
                | ServerCommand::Health(None)
                | ServerCommand::Stat { value: None, .. }
                | ServerCommand::Quests
                | ServerCommand::Clues
        )
    }
}

/// The command `line` says (a leading `/` is allowed).
pub fn parse(line: &str) -> Result<ServerCommand, String> {
    let line = line.trim();
    let line = line.strip_prefix('/').unwrap_or(line).trim_start();
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some(&name) = words.first() else {
        return Err("no command given; `help` lists them".into());
    };
    let args = &words[1..];
    let expect = |count: usize| {
        if args.len() == count {
            Ok(())
        } else {
            Err(format!("`{name}` takes {count} argument(s): {line}"))
        }
    };
    let rest = || line[name.len()..].trim().to_string();
    Ok(match name {
        "fill" => {
            expect(7)?;
            let (min, max) = parse_sized_box(&args[..6])?;
            ServerCommand::Fill {
                min,
                max,
                block: args[6].to_string(),
            }
        }
        "structure" => {
            expect(8)?;
            let (min, max) = parse_sized_box(&args[..6])?;
            ServerCommand::Structure {
                min,
                max,
                mod_id: args[6].to_string(),
                name: args[7].to_string(),
            }
        }
        "pour" => {
            expect(5)?;
            ServerCommand::Pour {
                pos: parse_pos(&args[..3])?,
                fluid: args[3].to_string(),
                amount: parse_number(args[4])?,
            }
        }
        "put" => {
            expect(6)?;
            ServerCommand::Put {
                pos: parse_pos(&args[..3])?,
                name: args[3].to_string(),
                amount: parse_number(args[4])?,
                what: args[5].to_string(),
            }
        }
        "hotbar" => {
            expect(2)?;
            let slot: usize = parse_number(args[0])?;
            if !(1..=defaria_core::hotbar::HOTBAR_SLOTS).contains(&slot) {
                return Err(format!("`hotbar` slots are 1 to 9: {line}"));
            }
            ServerCommand::Hotbar {
                slot: slot - 1,
                item: args[1].to_string(),
            }
        }
        "give" => {
            if args.len() != 2 && args.len() != 4 {
                return Err(format!(
                    "`give` takes an item and a count, and maybe a fluid and an amount: {line}"
                ));
            }
            let fluid = match args.get(2..4) {
                Some([fluid, amount]) => Some((fluid.to_string(), parse_number(amount)?)),
                _ => None,
            };
            ServerCommand::Give {
                item: args[0].to_string(),
                count: parse_number(args[1])?,
                fluid,
            }
        }
        "drop" => {
            if args.len() != 4 && args.len() != 5 {
                return Err(format!(
                    "`drop` takes a place, an item and maybe a count: {line}"
                ));
            }
            let at = DVec3::new(
                parse_number(args[0])?,
                parse_number(args[1])?,
                parse_number(args[2])?,
            );
            if !defaria_core::player::within_world(at) {
                return Err(format!(
                    "`drop` takes a place at most {} blocks from the middle of the world \
                     on each axis: {line}",
                    defaria_core::player::WORLD_LIMIT
                ));
            }
            let count: u32 = match args.get(4) {
                Some(count) => parse_number(count)?,
                None => 1,
            };
            if count == 0 {
                return Err(format!("`drop` drops at least one: {line}"));
            }
            ServerCommand::Drop {
                at,
                item: args[3].to_string(),
                count,
            }
        }
        "tp" => {
            expect(3)?;
            let at = DVec3::new(
                parse_number(args[0])?,
                parse_number(args[1])?,
                parse_number(args[2])?,
            );
            if !defaria_core::player::within_world(at) {
                return Err(format!(
                    "`tp` takes a place at most {} blocks from the middle of the world on \
                     each axis: {line}",
                    defaria_core::player::WORLD_LIMIT
                ));
            }
            ServerCommand::Teleport(at)
        }
        "loader" => {
            expect(4)?;
            let at = DVec3::new(
                parse_number(args[0])?,
                parse_number(args[1])?,
                parse_number(args[2])?,
            );
            if !defaria_core::player::within_world(at) {
                return Err(format!(
                    "`loader` takes a place at most {} blocks from the middle of the world \
                     on each axis: {line}",
                    defaria_core::player::WORLD_LIMIT
                ));
            }
            let radius: i32 = parse_number(args[3])?;
            if !(0..=MAX_LOADER_RADIUS).contains(&radius) {
                return Err(format!(
                    "`loader` reaches 0 to {MAX_LOADER_RADIUS} chunks: {line}"
                ));
            }
            ServerCommand::Loader { at, radius }
        }
        "wear" => {
            expect(1)?;
            let uses: f32 = parse_number(args[0])?;
            if !uses.is_finite() || uses < 0.0 {
                return Err(format!("`{uses}` isn't a number of uses: {line}"));
            }
            ServerCommand::Wear(uses)
        }
        "health" => ServerCommand::Health(match args {
            [] => None,
            [amount] => {
                let amount: f32 = parse_number(amount)?;
                if !amount.is_finite() || amount < 0.0 {
                    return Err(format!("`{amount}` isn't an amount of health: {line}"));
                }
                Some(amount)
            }
            _ => return Err(format!("`health` takes nothing, or an amount: {line}")),
        }),
        "stat" => {
            let (stat, value) = match args {
                [stat] => (stat, None),
                [stat, amount] => {
                    let amount: f32 = parse_number(amount)?;
                    if !amount.is_finite() || amount < 0.0 {
                        return Err(format!("`{amount}` isn't an amount: {line}"));
                    }
                    (stat, Some(amount))
                }
                _ => return Err(format!("`stat` takes a stat, and an amount or not: {line}")),
            };
            ServerCommand::Stat {
                stat: stat.to_string(),
                value,
            }
        }
        "quests" => {
            expect(0)?;
            ServerCommand::Quests
        }
        "quest" => {
            expect(1)?;
            ServerCommand::Quest(args[0].to_string())
        }
        "clues" => {
            expect(0)?;
            ServerCommand::Clues
        }
        "clue" => {
            expect(1)?;
            ServerCommand::Clue(args[0].to_string())
        }
        "random-ticks" => {
            expect(1)?;
            let per_chunk: u32 = parse_number(args[0])?;
            let most = defaria_core::world::CHUNK_VOLUME as u32;
            if per_chunk > most {
                return Err(format!(
                    "`random-ticks` takes at most {most}, a chunk's voxels: {line}"
                ));
            }
            ServerCommand::RandomTicks(per_chunk)
        }
        "evaporation" => {
            expect(1)?;
            let speed: f32 = parse_number(args[0])?;
            if !(speed.is_finite() && (0.0..=MAX_EVAPORATION).contains(&speed)) {
                return Err(format!(
                    "`{}` isn't a speed from 0 to {MAX_EVAPORATION}",
                    args[0]
                ));
            }
            ServerCommand::Evaporation(speed)
        }
        "fluids" => ServerCommand::Fluids(match args.len() {
            0 => None,
            6 => Some(parse_sized_box(args)?),
            _ => return Err(format!("`fluids` takes no arguments or 6: {line}")),
        }),
        "network" => {
            expect(3)?;
            ServerCommand::Network(parse_pos(args)?)
        }
        "time" if args.first() == Some(&"season") => match args {
            [_, name] => ServerCommand::Season((*name).into(), 1),
            [_, name, day] => ServerCommand::Season((*name).into(), parse_number(day)?),
            _ => return Err("expected time season <name> [day]".into()),
        },
        "time" => ServerCommand::Time(match args {
            [] => None,
            ["set", when] => Some(defaria_core::day::parse_time_of_day(when).ok_or_else(|| {
                format!(
                    "`{when}` isn't a time of day: midnight, sunrise, noon, sunset, a clock's \
                     HH:MM or a number from 0 to 1"
                )
            })?),
            _ => {
                return Err(format!(
                    "`time` takes nothing, `set` and a time of day, or `season` <name> [day]: {line}"
                ));
            }
        }),
        "weather" => {
            let seconds = |text: &str| match text.parse::<f64>() {
                Ok(seconds) if seconds > 0.0 && seconds <= MAX_WEATHER_SECONDS => Ok(seconds),
                _ => Err(format!(
                    "`{text}` isn't a number of seconds, more than 0 and at most \
                     {MAX_WEATHER_SECONDS}"
                )),
            };
            let strength = |text: &str| match text.parse::<f32>() {
                Ok(strength) if strength > 0.0 && strength <= 1.0 => Ok(strength),
                _ => Err(format!(
                    "`{text}` isn't a rain's strength, more than 0 and at most 1"
                )),
            };
            ServerCommand::Weather(match args {
                [] => None,
                ["clear"] => Some(("clear".into(), 0.0, None)),
                ["clear", time] => Some(("clear".into(), 0.0, Some(seconds(time)?))),
                [kind] => Some(((*kind).into(), 1.0, None)),
                [kind, how] => Some(((*kind).into(), strength(how)?, None)),
                [kind, how, time] if *kind != "clear" => {
                    Some(((*kind).into(), strength(how)?, Some(seconds(time)?)))
                }
                _ => {
                    return Err(format!(
                        "`weather` takes nothing, `clear` [seconds] or a weather name [strength \
                         [seconds]]: {line}"
                    ));
                }
            })
        }
        "planet" => ServerCommand::Planet(match args {
            [] => None,
            [planet] => Some((planet.to_string(), None)),
            [planet, who @ ..] => Some((planet.to_string(), Some(who.join(" ")))),
        }),
        "save" => {
            expect(0)?;
            ServerCommand::Save
        }
        "stop" => {
            expect(0)?;
            ServerCommand::Stop
        }
        "list" => {
            expect(0)?;
            ServerCommand::List
        }
        "help" => ServerCommand::Help,
        "say" => {
            let text = rest();
            if text.is_empty() {
                return Err("`say` takes something to say".into());
            }
            ServerCommand::Say(text)
        }
        "op" | "deop" => {
            let who = rest();
            if who.is_empty() {
                return Err(format!("`{name}` takes a player's name or id"));
            }
            if name == "op" {
                ServerCommand::Op(who)
            } else {
                ServerCommand::Deop(who)
            }
        }
        other => ServerCommand::Mod {
            name: other.to_owned(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        },
    })
}

/// A voxel, `x y z`.
fn parse_pos(args: &[&str]) -> Result<IVec3, String> {
    Ok(IVec3::new(
        parse_number(args[0])?,
        parse_number(args[1])?,
        parse_number(args[2])?,
    ))
}

/// Two corners, `x0 y0 z0 x1 y1 z1`, as the box's lowest and highest.
fn parse_box(args: &[&str]) -> Result<(IVec3, IVec3), String> {
    let (a, b) = (parse_pos(&args[..3])?, parse_pos(&args[3..6])?);
    Ok((a.min(b), a.max(b)))
}

/// [`parse_box`], holding at most [`MAX_BOX`] voxels.
fn parse_sized_box(args: &[&str]) -> Result<(IVec3, IVec3), String> {
    let (min, max) = parse_box(args)?;
    if box_volume(min, max) > MAX_BOX {
        return Err(format!(
            "that box is more than {MAX_BOX} voxels (256 a side); split it up"
        ));
    }
    Ok((min, max))
}

fn parse_number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("`{text}` isn't a valid number"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_command() {
        let cases = [
            (
                "fill 3 9 -2 1 4 5 red_lamp",
                ServerCommand::Fill {
                    min: IVec3::new(1, 4, -2),
                    max: IVec3::new(3, 9, 5),
                    block: "red_lamp".into(),
                },
            ),
            (
                "/pour 4 -5 6 water 0.25",
                ServerCommand::Pour {
                    pos: IVec3::new(4, -5, 6),
                    fluid: "water".into(),
                    amount: 0.25,
                },
            ),
            (
                "put 1 2 3 input 4 stone[ore=fixture:iron]",
                ServerCommand::Put {
                    pos: IVec3::new(1, 2, 3),
                    name: "input".into(),
                    amount: 4.0,
                    what: "stone[ore=fixture:iron]".into(),
                },
            ),
            (
                "hotbar 3 wrench",
                ServerCommand::Hotbar {
                    slot: 2,
                    item: "wrench".into(),
                },
            ),
            (
                "give bucket 2",
                ServerCommand::Give {
                    item: "bucket".into(),
                    count: 2,
                    fluid: None,
                },
            ),
            (
                "give bucket 1 water 0.5",
                ServerCommand::Give {
                    item: "bucket".into(),
                    count: 1,
                    fluid: Some(("water".into(), 0.5)),
                },
            ),
            (
                "tp 1 2.5 -3",
                ServerCommand::Teleport(DVec3::new(1.0, 2.5, -3.0)),
            ),
            (
                "loader 100 20.5 -40 2",
                ServerCommand::Loader {
                    at: DVec3::new(100.0, 20.5, -40.0),
                    radius: 2,
                },
            ),
            (
                "structure 5 6 7 1 2 3 fixture hut",
                ServerCommand::Structure {
                    min: IVec3::new(1, 2, 3),
                    max: IVec3::new(5, 6, 7),
                    mod_id: "fixture".into(),
                    name: "hut".into(),
                },
            ),
            (
                "drop 1 2.5 -3 lamp",
                ServerCommand::Drop {
                    at: DVec3::new(1.0, 2.5, -3.0),
                    item: "lamp".into(),
                    count: 1,
                },
            ),
            (
                "drop 1 2 3 stone[ore=fixture:iron] 7",
                ServerCommand::Drop {
                    at: DVec3::new(1.0, 2.0, 3.0),
                    item: "stone[ore=fixture:iron]".into(),
                    count: 7,
                },
            ),
            ("wear 12.5", ServerCommand::Wear(12.5)),
            ("health", ServerCommand::Health(None)),
            ("quests", ServerCommand::Quests),
            (
                "quest fixture:gather",
                ServerCommand::Quest("fixture:gather".into()),
            ),
            ("clues", ServerCommand::Clues),
            (
                "clue fixture:plaque",
                ServerCommand::Clue("fixture:plaque".into()),
            ),
            ("health 42.5", ServerCommand::Health(Some(42.5))),
            (
                "stat hunger",
                ServerCommand::Stat {
                    stat: "hunger".into(),
                    value: None,
                },
            ),
            (
                "stat fixture:hunger 7",
                ServerCommand::Stat {
                    stat: "fixture:hunger".into(),
                    value: Some(7.0),
                },
            ),
            ("random-ticks 64", ServerCommand::RandomTicks(64)),
            ("random-ticks 4096", ServerCommand::RandomTicks(4096)),
            (
                "fill 0 0 0 255 255 255 air",
                ServerCommand::Fill {
                    min: IVec3::ZERO,
                    max: IVec3::splat(255),
                    block: "air".into(),
                },
            ),
            ("evaporation 20", ServerCommand::Evaporation(20.0)),
            ("fluids", ServerCommand::Fluids(None)),
            (
                "fluids 4 -5 6 1 2 3",
                ServerCommand::Fluids(Some((IVec3::new(1, -5, 3), IVec3::new(4, 2, 6)))),
            ),
            (
                "network 1 -2 3",
                ServerCommand::Network(IVec3::new(1, -2, 3)),
            ),
            ("time", ServerCommand::Time(None)),
            ("planet", ServerCommand::Planet(None)),
            (
                "planet fixture:masses",
                ServerCommand::Planet(Some(("fixture:masses".into(), None))),
            ),
            (
                "planet fixture:masses Some One",
                ServerCommand::Planet(Some(("fixture:masses".into(), Some("Some One".into())))),
            ),
            (
                "time season Autumn 3",
                ServerCommand::Season("Autumn".into(), 3),
            ),
            (
                "weather sleet 0.75",
                ServerCommand::Weather(Some(("sleet".into(), 0.75, None))),
            ),
            ("time set noon", ServerCommand::Time(Some(0.5))),
            ("time set 18:00", ServerCommand::Time(Some(0.75))),
            ("time set 0.1", ServerCommand::Time(Some(0.1))),
            ("weather", ServerCommand::Weather(None)),
            (
                "weather clear",
                ServerCommand::Weather(Some(("clear".into(), 0.0, None))),
            ),
            (
                "weather clear 60",
                ServerCommand::Weather(Some(("clear".into(), 0.0, Some(60.0)))),
            ),
            (
                "weather rain",
                ServerCommand::Weather(Some(("rain".into(), 1.0, None))),
            ),
            (
                "weather rain 0.5 30",
                ServerCommand::Weather(Some(("rain".into(), 0.5, Some(30.0)))),
            ),
            ("save", ServerCommand::Save),
            (" / stop ", ServerCommand::Stop),
            ("list", ServerCommand::List),
            ("help", ServerCommand::Help),
            ("say  hello  all ", ServerCommand::Say("hello  all".into())),
            ("op Ada Lovelace", ServerCommand::Op("Ada Lovelace".into())),
            ("deop Ada", ServerCommand::Deop("Ada".into())),
        ];
        for (line, command) in cases {
            assert_eq!(parse(line), Ok(command), "{line}");
            let name = line.trim().trim_start_matches(['/', ' ']);
            let name = name.split_whitespace().next().unwrap();
            assert!(NAMES.contains(&name), "{name}");
        }
    }

    #[test]
    fn box_volumes_saturate() {
        assert_eq!(box_volume(IVec3::ZERO, IVec3::ONE), 8);
        assert_eq!(
            box_volume(IVec3::splat(i32::MIN), IVec3::splat(i32::MAX)),
            u64::MAX
        );
    }

    #[test]
    fn mistakes_are_errors() {
        for bad in [
            "",
            "/",
            "fill 1 2 3 4 5 6",
            "fill 1 2 3 4 5 x stone",
            "pour 1 2 3 water",
            "pour 1 2 3 water lots",
            "hotbar 0 wrench",
            "hotbar 10 wrench",
            "hotbar 1",
            "give bucket",
            "give bucket 1 water",
            "give bucket lots",
            "tp 1 2",
            "loader 1 2 3",
            "loader 1 2 3 -1",
            "loader 1 2 3 9",
            "loader 1 2 1e30 2",
            "structure 1 2 3 4 5 6 fixture",
            "structure 0 0 0 2000000000 0 0 fixture hut",
            "quests all",
            "quest",
            "quest a b",
            "clues all",
            "clue",
            "clue a b",
            "drop 1 2 3",
            "drop 1 2 3 lamp 0",
            "drop 1 2 3 lamp many",
            "drop 1 2 1e30 lamp",
            "wear",
            "wear -1",
            "wear lots",
            "health -1",
            "health 1 2",
            "health lots",
            "stat",
            "stat hunger -1",
            "stat hunger 1 2",
            "tp 1 2 inf",
            "tp 1e30 1e30 1e30",
            "tp 0 0 10000001",
            "random-ticks 4294967295",
            "random-ticks 4097",
            "evaporation 1e9",
            "fill -2000000000 0 0 2000000000 0 0 stone",
            "fill -2000000000 -2000000000 -2000000000 2000000000 2000000000 2000000000 stone",
            "fill 0 0 0 256 255 255 stone",
            "fluids -2000000000 -2000000000 -2000000000 2000000000 2000000000 2000000000",
            "random-ticks many",
            "evaporation -1",
            "evaporation NaN",
            "fluids all",
            "fluids 1 2 3",
            "network 1 2",
            "save now",
            "time set",
            "time season",
            "time season fall -1",
            "weather hail NaN",
            "weather clear 1 2",
            "time set later",
            "time noon",
            "time set 25:00",
            "say",
            "op",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        // A name the engine hasn't is a mod's, if one registered it: the
        // server says when it runs.
        assert_eq!(
            parse("jump high"),
            Ok(ServerCommand::Mod {
                name: "jump".into(),
                args: vec!["high".into()]
            })
        );
    }
}
