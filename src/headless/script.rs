//! The script format and its parser. See the [module docs](super) for
//! the commands.

use std::path::PathBuf;

use bevy::prelude::*;
use defaria_core::player::{EYE_HEIGHT, feet_below, within_world};
pub use defaria_server::command::ServerCommand;

/// A parsed script. See the module docs for the format.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Script {
    /// The folder of `assets/` to load mods from (`mods <folder>`, before
    /// any command), if not `mods`.
    pub mods: Option<String>,
    /// The planet a new world is put on, by id (`planet <id>`, before
    /// any command), if not the first loaded.
    pub planet: Option<String>,
    pub commands: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Wait(u32),
    Press(Button),
    Release(Button),
    MoveMouse(Vec2),
    Cursor(Vec2),
    /// Puts the cursor on what says this on screen.
    Point(String),
    Scroll(f32),
    Screenshot(PathBuf),
    Grain,
    Inspect(String),
    /// A server command (`fill`, `give`, `fluids`, ...; see
    /// `defaria_server::command`), sent to the server as the line it was.
    Server {
        line: String,
        command: ServerCommand,
    },
    Camera {
        position: bevy::math::DVec3,
        /// Degrees left of north.
        yaw: f32,
        /// Degrees up.
        pitch: f32,
    },
    Timing,
    /// Report this many of the busiest frame's systems.
    Systems(usize),
    /// Report this many of the slowest frames, and of the server's ticks,
    /// as the frame profiler has them, or save its recording.
    Profile(Profile),
    Settle,
    /// Wait until joining a server is done, one way or the other.
    Joined,
    /// How long a server has to answer, in seconds.
    ConnectTimeout(f32),
    Memory,
    /// Print the sounds played since the last `sounds`.
    Sounds,
    /// Open the widget gallery.
    Gallery,
    Lookups {
        min: IVec3,
        max: IVec3,
    },
    /// Type this text, a key press and release per character.
    Type(String),
    /// Load the mods again and play on with them, as editing them does in
    /// the windowed game.
    ReloadMods,
    /// Give the player a light at its eyes of these red, green and blue
    /// levels, or take it away.
    PlayerLight(Option<Vec3>),
    /// Put a light of these red, green and blue levels at a position in
    /// the world, standing still, beside any others; or, with none, take
    /// them all away.
    Light(Option<(bevy::math::DVec3, Vec3)>),
    /// Draw this many levels of distant land, whatever the settings say.
    DistantLand(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Profile {
    Report(usize),
    Save(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Button {
    Key(KeyCode),
    Mouse(MouseButton),
}

impl Script {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("can't read {}: {error}", path.display()))?;
        Self::parse(&text).map_err(|error| format!("{}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut mods, mut planet) = (None, None);
        let mut commands = Vec::new();
        let mut first = true;
        for (index, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let at = |error: String| format!("line {}: {error}", index + 1);
            if let Some(folder) = line.strip_prefix("mods ").map(str::trim) {
                // The content loads before the script starts.
                if !first {
                    return Err(at("`mods` comes before every command".into()));
                }
                if folder.is_empty() || folder.contains(char::is_whitespace) {
                    return Err(at(format!("`mods` takes one folder of assets/: {line}")));
                }
                mods = Some(folder.to_owned());
            } else if let Some(id) =
                (line.strip_prefix("planet ").map(str::trim)).filter(|_| commands.is_empty())
            {
                // The world opens on it before the script starts. (After
                // a command, it's the server's `planet`, which sends the
                // player to another.)
                if id.is_empty() || id.contains(char::is_whitespace) {
                    return Err(at(format!("`planet` takes one planet's id: {line}")));
                }
                planet = Some(id.to_owned());
            } else {
                parse_line(line, &mut commands).map_err(at)?;
            }
            first = false;
        }
        Ok(Self {
            mods,
            planet,
            commands,
        })
    }
}

fn parse_line(line: &str, commands: &mut Vec<Command>) -> Result<(), String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let args = &words[1..];
    let expect = |count: usize| {
        if args.len() == count {
            Ok(())
        } else {
            Err(format!("`{}` takes {count} argument(s): {line}", words[0]))
        }
    };
    if defaria_server::command::NAMES.contains(&words[0]) {
        let command = defaria_server::command::parse(line)?;
        commands.push(Command::Server {
            line: line.to_string(),
            command,
        });
        return Ok(());
    }
    match words[0] {
        // Any server command, a mod's too (`commands.register`), whose
        // names the parser can't know before the scripts load.
        "command" => {
            let rest = line.trim_start()["command".len()..].trim();
            if rest.is_empty() {
                return Err(format!("`command` takes a server command: {line}"));
            }
            commands.push(Command::Server {
                line: rest.to_string(),
                command: defaria_server::command::parse(rest)?,
            });
        }
        "type" => {
            let text = line.trim_start()["type".len()..].trim();
            if text.is_empty() {
                return Err(format!("`type` takes some text: {line}"));
            }
            commands.push(Command::Type(text.to_owned()));
        }
        "wait" => {
            expect(1)?;
            commands.push(Command::Wait(parse_number(args[0])?));
        }
        "press" => {
            expect(1)?;
            commands.push(Command::Press(parse_button(args[0])?));
        }
        "release" => {
            expect(1)?;
            commands.push(Command::Release(parse_button(args[0])?));
        }
        "hold" => {
            expect(2)?;
            let button = parse_button(args[0])?;
            commands.extend([
                Command::Press(button),
                Command::Wait(parse_number(args[1])?),
                Command::Release(button),
            ]);
        }
        "mouse" => {
            expect(2)?;
            commands.push(Command::MoveMouse(Vec2::new(
                parse_number(args[0])?,
                parse_number(args[1])?,
            )));
        }
        "cursor" => {
            expect(2)?;
            commands.push(Command::Cursor(Vec2::new(
                parse_number(args[0])?,
                parse_number(args[1])?,
            )));
        }
        "point" | "click" => {
            let label = line.trim_start()[words[0].len()..].trim();
            if label.is_empty() {
                return Err(format!(
                    "`{}` takes what something on screen says: {line}",
                    words[0]
                ));
            }
            commands.push(Command::Point(label.to_owned()));
            if words[0] == "click" {
                let left = Button::Mouse(MouseButton::Left);
                commands.extend([
                    Command::Wait(1),
                    Command::Press(left),
                    Command::Wait(1),
                    Command::Release(left),
                ]);
            }
        }
        "scroll" => {
            expect(1)?;
            commands.push(Command::Scroll(parse_number(args[0])?));
        }
        "screenshot" => {
            expect(1)?;
            commands.push(Command::Screenshot(PathBuf::from(args[0])));
        }
        "grain" => {
            expect(0)?;
            commands.push(Command::Grain);
        }
        "inspect" => {
            expect(1)?;
            commands.push(Command::Inspect(args[0].to_string()));
        }
        "camera" => {
            expect(5)?;
            let position = parse_place([&args[0], &args[1], &args[2]], line)?;
            // The server checks the feet in the client's teleport.
            if !within_world(feet_below(position, EYE_HEIGHT)) {
                return Err(format!(
                    "camera would put the player outside the world: {line}"
                ));
            }
            commands.push(Command::Camera {
                position,
                yaw: parse_number(args[3])?,
                pitch: parse_number(args[4])?,
            });
        }
        "timing" => {
            expect(0)?;
            commands.push(Command::Timing);
        }
        "systems" => {
            let count = match args {
                [] => 12,
                [count] => parse_number(count)?,
                _ => return Err(format!("`systems` takes a count or nothing: {line}")),
            };
            commands.push(Command::Systems(count));
        }
        "profile" => {
            let profile = match args {
                [] => Profile::Report(3),
                ["save", path] => Profile::Save(PathBuf::from(path)),
                [count] => Profile::Report(parse_number(count)?),
                _ => {
                    return Err(format!(
                        "`profile` takes a count, `save <path>` or nothing: {line}"
                    ));
                }
            };
            commands.push(Command::Profile(profile));
        }
        "settle" => {
            expect(0)?;
            commands.push(Command::Settle);
        }
        "joined" => {
            expect(0)?;
            commands.push(Command::Joined);
        }
        "connect-timeout" => {
            expect(1)?;
            let seconds: f32 = parse_number(args[0])?;
            if !(seconds > 0.0 && seconds.is_finite()) {
                return Err(format!(
                    "`connect-timeout` takes seconds, more than 0: {line}"
                ));
            }
            commands.push(Command::ConnectTimeout(seconds));
        }
        "memory" => {
            expect(0)?;
            commands.push(Command::Memory);
        }
        "sounds" => {
            expect(0)?;
            commands.push(Command::Sounds);
        }
        "gallery" => {
            expect(0)?;
            commands.push(Command::Gallery);
        }
        "reload-mods" => {
            expect(0)?;
            commands.push(Command::ReloadMods);
        }
        "distant-land" => {
            expect(1)?;
            let levels = (args[0].parse::<u8>().ok())
                .filter(|&levels| levels <= defaria_core::far::MAX_LEVELS)
                .ok_or_else(|| format!("`distant-land` takes 0 to 5 levels: {line}"))?;
            commands.push(Command::DistantLand(levels));
        }
        "player-light" => {
            let light = match args {
                ["off"] => None,
                [r, g, b] => Some(parse_levels([r, g, b], line)?),
                _ => {
                    return Err(format!(
                        "`player-light` takes three levels or `off`: {line}"
                    ));
                }
            };
            commands.push(Command::PlayerLight(light));
        }
        "light" => {
            let light = match args {
                ["off"] => None,
                [x, y, z, r, g, b] => Some((
                    parse_place([x, y, z], line)?,
                    parse_levels([r, g, b], line)?,
                )),
                _ => {
                    return Err(format!(
                        "`light` takes a position and three levels, or `off`: {line}"
                    ));
                }
            };
            commands.push(Command::Light(light));
        }
        "lookups" => {
            expect(6)?;
            let (min, max) = parse_box(args)?;
            commands.push(Command::Lookups { min, max });
        }
        other => return Err(format!("unknown command `{other}`")),
    }
    Ok(())
}

/// Two corners, `x0 y0 z0 x1 y1 z1`, as the box's lowest and highest.
fn parse_box(args: &[&str]) -> Result<(IVec3, IVec3), String> {
    let corner = |at: usize| -> Result<IVec3, String> {
        Ok(IVec3::new(
            parse_number(args[at])?,
            parse_number(args[at + 1])?,
            parse_number(args[at + 2])?,
        ))
    };
    let (a, b) = (corner(0)?, corner(3)?);
    Ok((a.min(b), a.max(b)))
}

/// Like a server teleport, a camera or placed light must fit the world
/// before any system converts it to an integer coordinate.
fn parse_place([x, y, z]: [&&str; 3], line: &str) -> Result<bevy::math::DVec3, String> {
    let at = bevy::math::DVec3::new(parse_number(x)?, parse_number(y)?, parse_number(z)?);
    if !within_world(at) {
        return Err(format!("position outside the world: {line}"));
    }
    Ok(at)
}

/// Three light levels, red, green and blue, each 0 to `MAX_LIGHT`.
fn parse_levels([r, g, b]: [&&str; 3], line: &str) -> Result<Vec3, String> {
    let levels = Vec3::new(parse_number(r)?, parse_number(g)?, parse_number(b)?);
    let max = defaria_core::content::MAX_LIGHT as f32;
    if !levels.cmpge(Vec3::ZERO).all() || !levels.cmple(Vec3::splat(max)).all() {
        return Err(format!("light levels are 0 to {max}: {line}"));
    }
    Ok(levels)
}

fn parse_number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse()
        .map_err(|_| format!("`{text}` isn't a valid number"))
}

/// A key or mouse button by the name settings save bindings by
/// (`defaria_core::settings::Binding`): a `KeyCode`'s, or `MouseLeft`,
/// `MouseRight`, `MouseMiddle`, `MouseBack`, `MouseForward`.
pub(super) fn parse_button(name: &str) -> Result<Button, String> {
    use defaria_core::settings::Binding;
    let unknown =
        || format!("unknown button `{name}` (use KeyCode names like `KeyW`, or `MouseLeft`)");
    match Binding::parse(name).map_err(|_| unknown())? {
        Binding::Key(key) => Ok(Button::Key(key)),
        Binding::Mouse(button) => Ok(Button::Mouse(button)),
        Binding::Typed(_) => Err(unknown()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server command, as the script parser hands it on.
    fn server(line: &str) -> Command {
        Command::Server {
            line: line.into(),
            command: defaria_server::command::parse(line).unwrap(),
        }
    }

    /// `mods` names the folder to load mods from, before any command.
    #[test]
    fn mods_comes_first() {
        let script =
            Script::parse("# a scenario\nmods test-mods  # the test mods\nwait 1").unwrap();
        assert_eq!(script.mods.as_deref(), Some("test-mods"));
        assert_eq!(script.commands, [Command::Wait(1)]);
        assert_eq!(Script::parse("wait 1").unwrap().mods, None);
        for bad in [
            "wait 1\nmods test-mods",
            "mods a b",
            "mods test-mods\nmods mods",
        ] {
            assert!(Script::parse(bad).is_err(), "{bad}");
        }
    }

    /// `point` and `click` take all the words after them, a comment left out.
    #[test]
    fn pointing_takes_words() {
        let script = Script::parse("point Page: Stone Pickaxe  # its slot\nclick Fit it").unwrap();
        assert_eq!(
            script.commands,
            [
                Command::Point("Page: Stone Pickaxe".into()),
                Command::Point("Fit it".into()),
                Command::Wait(1),
                Command::Press(Button::Mouse(MouseButton::Left)),
                Command::Wait(1),
                Command::Release(Button::Mouse(MouseButton::Left)),
            ]
        );
        for bad in ["point", "click"] {
            assert!(Script::parse(bad).is_err(), "{bad}");
        }
    }

    /// `planet` names the planet a new world is put on, before any
    /// command; after one, it's the server's command, which sends the
    /// player to another.
    #[test]
    fn planet_comes_before_the_commands() {
        let script = Script::parse("mods test-mods\nplanet fixture:masses\nwait 1").unwrap();
        assert_eq!(script.planet.as_deref(), Some("fixture:masses"));
        assert_eq!(script.commands, [Command::Wait(1)]);
        assert_eq!(Script::parse("wait 1").unwrap().planet, None);
        let hop = Script::parse("wait 1\nplanet fixture:masses").unwrap();
        assert_eq!(hop.planet, None);
        assert_eq!(hop.commands.len(), 2);
        for bad in ["planet a b", "planet fixture:masses\nmods x"] {
            assert!(Script::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_every_command() {
        let script = Script::parse(
            "# comment\n\
             wait 2\n\
             press KeyW # trailing comment\n\
             release Space\n\
             hold MouseLeft 3\n\
             mouse 10 -5.5\n\
             cursor 640 360.5\n\
             scroll -2\n\
             \n\
             screenshot target/a.png\n\
             grain\n\
             inspect Transform\n\
             fill 3 9 -2 1 4 5 red_lamp\n\
             camera 1 2.5 3 90 -45\n\
             timing\n\
             systems\n\
             systems 5\n\
             profile\n\
             profile 5\n\
             profile save out/frames.json\n\
             settle\n\
             joined\n\
             connect-timeout 0.5\n\
             pour 4 -5 6 water 0.25\n\
             fluids\n\
             fluids 4 -5 6 1 2 3\n\
             network 1 -2 3\n\
             put 1 2 3 input 4 stone[ore=fixture:iron]
             type  Iron ore 2 \n\
             random-ticks 64\n\
             evaporation 20\n\
             time set noon\n\
             memory\n\
             sounds\n\
             gallery\n\
             reload-mods\n\
             player-light 15 14 12\n\
             player-light off\n\
             distant-land 2\n\
             light 1.5 2 -3 14 12 8\n\
             light off\n\
             lookups 5 0 -1 1 2 3\n\
             give bucket 2\n\
             give bucket 1 water 0.5\n",
        )
        .unwrap();
        assert_eq!(
            script.commands,
            vec![
                Command::Wait(2),
                Command::Press(Button::Key(KeyCode::KeyW)),
                Command::Release(Button::Key(KeyCode::Space)),
                Command::Press(Button::Mouse(MouseButton::Left)),
                Command::Wait(3),
                Command::Release(Button::Mouse(MouseButton::Left)),
                Command::MoveMouse(Vec2::new(10.0, -5.5)),
                Command::Cursor(Vec2::new(640.0, 360.5)),
                Command::Scroll(-2.0),
                Command::Screenshot(PathBuf::from("target/a.png")),
                Command::Grain,
                Command::Inspect("Transform".into()),
                server("fill 3 9 -2 1 4 5 red_lamp"),
                Command::Camera {
                    position: bevy::math::DVec3::new(1.0, 2.5, 3.0),
                    yaw: 90.0,
                    pitch: -45.0,
                },
                Command::Timing,
                Command::Systems(12),
                Command::Systems(5),
                Command::Profile(Profile::Report(3)),
                Command::Profile(Profile::Report(5)),
                Command::Profile(Profile::Save("out/frames.json".into())),
                Command::Settle,
                Command::Joined,
                Command::ConnectTimeout(0.5),
                server("pour 4 -5 6 water 0.25"),
                server("fluids"),
                server("fluids 4 -5 6 1 2 3"),
                server("network 1 -2 3"),
                server("put 1 2 3 input 4 stone[ore=fixture:iron]"),
                Command::Type("Iron ore 2".into()),
                server("random-ticks 64"),
                server("evaporation 20"),
                server("time set noon"),
                Command::Memory,
                Command::Sounds,
                Command::Gallery,
                Command::ReloadMods,
                Command::PlayerLight(Some(Vec3::new(15.0, 14.0, 12.0))),
                Command::PlayerLight(None),
                Command::DistantLand(2),
                Command::Light(Some((
                    bevy::math::DVec3::new(1.5, 2.0, -3.0),
                    Vec3::new(14.0, 12.0, 8.0)
                ))),
                Command::Light(None),
                Command::Lookups {
                    min: IVec3::new(1, 0, -1),
                    max: IVec3::new(5, 2, 3),
                },
                server("give bucket 2"),
                server("give bucket 1 water 0.5"),
            ]
        );
    }

    #[test]
    fn parse_errors_name_the_line() {
        let error = Script::parse("wait 1\npress KeyQQ").unwrap_err();
        assert!(error.starts_with("line 2:"), "{error}");
        assert!(Script::parse("jump").is_err());
        assert!(Script::parse("type").is_err());
        assert!(Script::parse("player-light 16 0 0").is_err());
        assert!(Script::parse("player-light 1 2").is_err());
        assert!(Script::parse("distant-land 6").is_err());
        assert!(Script::parse("distant-land").is_err());
        assert!(Script::parse("light 0 0 0 16 0 0").is_err());
        assert!(Script::parse("light 0 0 0").is_err());
        assert!(Script::parse("reload-mods now").is_err());
        assert!(Script::parse("wait").is_err());
        assert!(Script::parse("wait soon").is_err());
        assert!(Script::parse("grain 3").is_err());
        assert!(Script::parse("network 1 2").is_err());
        assert!(Script::parse("hotbar 0 wrench").is_err());
        assert!(Script::parse("hotbar 10 wrench").is_err());
        assert!(Script::parse("hotbar 1").is_err());
        assert!(Script::parse("fill 1 2 3 4 5 6").is_err());
        // Any line, a mod's command's too, after `command`.
        assert_eq!(
            Script::parse("command greet Ada").unwrap().commands,
            [server("greet Ada")]
        );
        assert_eq!(
            Script::parse("command fill 1 2 3 4 5 6 stone")
                .unwrap()
                .commands,
            [server("fill 1 2 3 4 5 6 stone")]
        );
        assert!(Script::parse("command").is_err());
        assert!(Script::parse("fill 1 2 3 4 5 x stone").is_err());
        assert!(Script::parse("camera 1 2 3 4").is_err());
        for x in ["2147483633", "-10000000.01", "NaN", "inf"] {
            assert!(Script::parse(&format!("camera {x} 205 0.5 0 0")).is_err());
            assert!(Script::parse(&format!("light {x} 205 0.5 1 2 3")).is_err());
        }
        assert!(Script::parse("camera -10000000 0 10000000 0 0").is_ok());
        assert!(Script::parse("camera 0 -9999998.45 0 0 0").is_err());
        assert!(Script::parse("camera 0 -9999998.44 0 0 0").is_ok());
        assert!(Script::parse("light 0 -10000000 0 1 2 3").is_ok());
        assert!(Script::parse("timing now").is_err());
        assert!(Script::parse("settle 5").is_err());
        assert!(Script::parse("cursor 4").is_err());
        assert!(Script::parse("scroll").is_err());
        assert!(Script::parse("pour 1 2 3 water").is_err());
        assert!(Script::parse("pour 1 2 3 water lots").is_err());
        assert!(Script::parse("fluids all").is_err());
        assert!(Script::parse("systems all").is_err());
        assert!(Script::parse("systems 1 2").is_err());
        assert!(Script::parse("profile all").is_err());
        assert!(Script::parse("profile save").is_err());
        assert!(Script::parse("fluids 1 2 3").is_err());
        assert!(Script::parse("fluids 1 2 3 4 5 six").is_err());
        assert!(Script::parse("random-ticks").is_err());
        assert!(Script::parse("random-ticks many").is_err());
        assert!(Script::parse("evaporation").is_err());
        assert!(Script::parse("evaporation -1").is_err());
        assert!(Script::parse("evaporation NaN").is_err());
        assert!(Script::parse("memory all").is_err());
        assert!(Script::parse("lookups 1 2 3 4 5").is_err());
        assert!(Script::parse("give bucket").is_err());
        assert!(Script::parse("give bucket 1 water").is_err());
        assert!(Script::parse("give bucket lots").is_err());
    }
}
