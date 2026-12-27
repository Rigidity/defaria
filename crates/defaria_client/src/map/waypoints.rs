//! Waypoints: places the player has marked, each with a name and a colour,
//! kept for the planet they're on beside its map's tiles.
//!
//! Only the player makes them ([`super::waypoint_editor`]). All the game
//! marks by itself is where they left their things ([`super::graves`]), so
//! it never gives away what's to be found. What shows them is
//! [`super::markers`].

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use defaria_core::{
    chat::{ChatKind, ChatLine},
    save::write_replacing,
};
use serde::{Deserialize, Serialize};

use crate::chat::ChatLog;

/// A planet's waypoints, in its map's folder.
pub const WAYPOINTS_FILE: &str = "waypoints.json5";
/// The format of [`WAYPOINTS_FILE`] this build reads and writes.
const FORMAT: u32 = 1;
/// The most characters a name has.
pub const MAX_NAME: usize = 32;

/// A place marked on the map and in the world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waypoint {
    pub name: String,
    /// The block it marks.
    pub at: [i32; 3],
    /// Which of the theme's waypoint colours it has
    /// (`UiTheme::waypoint_color`).
    pub color: u8,
    /// Whether it shows on the minimap and in the world: one that doesn't
    /// is on the map screen alone, faint.
    pub shown: bool,
}

impl Waypoint {
    pub fn block(&self) -> IVec3 {
        IVec3::from_array(self.at)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaypointFile {
    format: u32,
    waypoints: Vec<Waypoint>,
}

/// Names one of the planet's waypoints while the game runs; it isn't saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub struct WaypointId(u32);

/// The waypoints of the planet the player's on.
#[derive(Resource, Debug, Default)]
pub struct Waypoints {
    /// Where they're kept, if they are.
    file: Option<PathBuf>,
    list: Vec<(WaypointId, Waypoint)>,
    /// The last id given.
    last: u32,
    /// What went wrong with the file, until the player's told.
    problem: Option<String>,
}

fn read(path: &Path) -> Result<Vec<Waypoint>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    // The format first: another's may have other fields.
    #[derive(Deserialize)]
    struct Format {
        format: u32,
    }
    let Format { format } = json5::from_str(&text).map_err(|error| error.to_string())?;
    if format != FORMAT {
        return Err(format!("its format is {format}, not {FORMAT}"));
    }
    let file: WaypointFile = json5::from_str(&text).map_err(|error| error.to_string())?;
    Ok(file.waypoints)
}

impl Waypoints {
    /// The waypoints kept in the map folder `folder`, or only in memory. A
    /// file that can't be made sense of is left alone: those made since are
    /// only in memory.
    pub fn open(folder: Option<&Path>) -> Self {
        let mut opened = Self::default();
        let Some(file) = folder.map(|folder| folder.join(WAYPOINTS_FILE)) else {
            return opened;
        };
        match read(&file) {
            Ok(waypoints) => {
                for waypoint in waypoints {
                    opened.push(waypoint);
                }
                opened.file = Some(file);
            }
            Err(error) => {
                opened.problem = Some(format!(
                    "The waypoints here can't be read, so those made now won't be saved. {}: \
                     {error}",
                    file.display()
                ));
            }
        }
        opened
    }

    pub fn iter(&self) -> impl Iterator<Item = (WaypointId, &Waypoint)> {
        (self.list.iter()).map(|(id, waypoint)| (*id, waypoint))
    }

    pub fn get(&self, id: WaypointId) -> Option<&Waypoint> {
        self.iter()
            .find_map(|(of, waypoint)| (of == id).then_some(waypoint))
    }

    /// The name of a new one that isn't given any: `Waypoint 3`, the first
    /// that's free.
    pub fn free_name(&self) -> String {
        (1..)
            .map(|number| format!("Waypoint {number}"))
            .find(|name| self.iter().all(|(_, waypoint)| waypoint.name != *name))
            .expect("there are more numbers than waypoints")
    }

    fn push(&mut self, waypoint: Waypoint) -> WaypointId {
        self.last += 1;
        let id = WaypointId(self.last);
        self.list.push((id, waypoint));
        id
    }

    /// Adds a waypoint, or with an `id` puts it in that one's place, and
    /// saves them.
    pub fn put(&mut self, id: Option<WaypointId>, waypoint: Waypoint) -> WaypointId {
        let old = id.and_then(|id| self.list.iter_mut().find(|(of, _)| *of == id));
        let id = match old {
            Some((id, old)) => {
                *old = waypoint;
                *id
            }
            None => self.push(waypoint),
        };
        self.save();
        id
    }

    /// Removes a waypoint, and saves the rest.
    pub fn remove(&mut self, id: WaypointId) {
        self.list.retain(|(of, _)| *of != id);
        self.save();
    }

    /// Written at once, as the settings are: they change only when the
    /// player presses a button.
    fn save(&mut self) {
        let Some(path) = &self.file else {
            return;
        };
        let file = WaypointFile {
            format: FORMAT,
            waypoints: self.iter().map(|(_, waypoint)| waypoint.clone()).collect(),
        };
        let written = json5::to_string(&file)
            .map_err(io::Error::other)
            .and_then(|text| {
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                write_replacing(path, text.as_bytes())
            });
        if let Err(error) = written {
            self.problem = Some(format!("The waypoints couldn't be saved: {error}"));
        }
    }
}

/// Tells the player in chat when the waypoints can't be read or saved.
pub fn say_what_went_wrong(
    mut waypoints: ResMut<Waypoints>,
    log: Option<ResMut<ChatLog>>,
    time: Res<Time<Real>>,
) {
    // Not a change of the waypoints.
    let Some(problem) = waypoints.bypass_change_detection().problem.take() else {
        return;
    };
    warn!("{problem}");
    if let Some(mut log) = log {
        let line = ChatLine {
            kind: ChatKind::Refused,
            from: None,
            text: problem,
        };
        log.push(line, time.elapsed_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::testing::temp_folder;

    fn waypoint(name: &str) -> Waypoint {
        Waypoint {
            name: name.into(),
            at: [-3, 70, 12],
            color: 2,
            shown: true,
        }
    }

    fn names(waypoints: &Waypoints) -> Vec<String> {
        (waypoints.iter().map(|(_, waypoint)| waypoint.name.clone())).collect()
    }

    #[test]
    fn waypoints_come_back_as_they_were_left() {
        let folder = temp_folder("waypoints").join("planet");
        let mut waypoints = Waypoints::open(Some(&folder));
        let home = waypoints.put(None, waypoint("Home \"base\""));
        let mine = waypoints.put(None, waypoint("Mine"));
        waypoints.put(None, waypoint("Lake"));
        let hidden = Waypoint {
            shown: false,
            ..waypoint("Old mine")
        };
        assert_eq!(waypoints.put(Some(mine), hidden.clone()), mine);
        waypoints.remove(home);
        assert_eq!(waypoints.get(home), None);

        let again = Waypoints::open(Some(&folder));
        assert_eq!(names(&again), ["Old mine", "Lake"]);
        assert_eq!(again.iter().next().unwrap().1, &hidden);
        assert_eq!(names(&Waypoints::open(None)), [""; 0]);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_left_alone() {
        let folder = temp_folder("waypoints-odd");
        let file = folder.join(WAYPOINTS_FILE);
        for text in ["{format: 2, places: []}", "not json5"] {
            std::fs::write(&file, text).unwrap();
            let mut waypoints = Waypoints::open(Some(&folder));
            waypoints.put(None, waypoint("Home"));
            assert_eq!(names(&waypoints), ["Home"]);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
            assert!(waypoints.problem.is_some());
        }
    }

    /// The player's told once, and what shows the waypoints doesn't take it
    /// for a change of them.
    #[test]
    fn the_player_is_told_what_went_wrong() {
        #[derive(Resource, Default)]
        struct Changes(u32);
        let folder = temp_folder("waypoints-told");
        std::fs::write(folder.join(WAYPOINTS_FILE), "{format: 2}").unwrap();
        let mut app = App::new();
        app.insert_resource(Waypoints::open(Some(&folder)))
            .init_resource::<ChatLog>()
            .init_resource::<Time<Real>>()
            .init_resource::<Changes>()
            .add_systems(
                Update,
                (
                    say_what_went_wrong,
                    (|mut changes: ResMut<Changes>| changes.0 += 1)
                        .run_if(resource_changed::<Waypoints>),
                )
                    .chain(),
            );
        for _ in 0..2 {
            app.update();
            let lines = &app.world().resource::<ChatLog>().lines;
            assert_eq!(lines.len(), 1);
            assert!(lines[0].0.text.contains("won't be saved"));
        }
        // Once, as they were read.
        assert_eq!(app.world().resource::<Changes>().0, 1);
    }

    #[test]
    fn a_waypoint_given_no_name_has_the_first_free() {
        let mut waypoints = Waypoints::default();
        assert_eq!(waypoints.free_name(), "Waypoint 1");
        let first = waypoints.put(None, waypoint("Waypoint 1"));
        waypoints.put(None, waypoint("Waypoint 2"));
        assert_eq!(waypoints.free_name(), "Waypoint 3");
        waypoints.remove(first);
        assert_eq!(waypoints.free_name(), "Waypoint 1");
    }
}
