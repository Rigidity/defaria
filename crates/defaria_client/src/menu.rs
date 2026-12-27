//! The main menu, in [`GameState::Menu`]: **Singleplayer** lists the saved
//! worlds in [`WorldsFolder`], the most recently played first, to play,
//! or to delete (each world's **Delete**, then **Delete forever** on the
//! page that asks to be sure);
//! **New world** asks for a name and a seed (a number, or any text, or
//! nothing for a random one) and creates it; **Multiplayer** lists the
//! saved servers, to add, edit and join ([`multiplayer`]); **Settings** are
//! the player's (`settings_screen`); **Quit** quits.
//!
//! Playing a world puts its folder in [`WorldFolder`] and starts playing;
//! whoever runs the server (`defaria::integrated`) opens it from there. If
//! it can't be opened, the menu comes back and says why; and if some of the
//! mods didn't load, a page says so before a world is played ([`warning`]).
//! Each page is a screen of its own ([`MenuPage`]), replaced by the next;
//! Escape doesn't close it. Its buttons take a left click once it's been
//! open a moment ([`MenuClick`]).
//!
//! Coming back to the menu from a server opens the Multiplayer screen, or,
//! if the server went, says why.

pub mod multiplayer;
pub mod warning;

use std::time::Duration;

use bevy::{
    ecs::system::SystemParam,
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};
use defaria_core::{
    content::Content,
    save::{self, SavedWorld, WorldFolder, WorldRefused, WorldUnsaved},
};

use crate::{
    connecting::ConnectStatus,
    frame::{PANEL, button_row, dim_label, panel},
    session::{GameState, WorldsFolder},
    settings_screen::OpenSettings,
    star_chart::{StarChart, list_and_chart, list_title, star_sky},
    ui::{
        Prominent, TextField, UiScreen, UiTheme, button, button_node, plain_button,
        screen::StaysOnEscape, scroll_panel, text_field,
    },
};

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MenuPage>()
            .add_systems(
                OnEnter(GameState::Menu),
                (spawn_menu_camera, open_first_page),
            )
            .add_plugins(multiplayer::MultiplayerMenuPlugin);
    }
}

/// A page of the menu: its root. Opening another despawns it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(UiScreen, StaysOnEscape)]
pub enum MenuPage {
    Main,
    Worlds,
    NewWorld,
    /// Asking to be sure a world should be deleted.
    DeleteWorld,
    /// The saved servers.
    Servers,
    AddServer,
    EditServer,
    /// Connecting to a server, with how far it's got.
    Connecting,
    /// Why connecting to a server failed, or why it went.
    ConnectError,
    /// Why a world couldn't be opened.
    WorldRefused,
    /// The world just left wasn't all saved.
    WorldUnsaved,
    /// Some of the mods didn't load, before playing a world.
    ModErrors,
}

/// How wide the pages' text fields are: as wide as a page has room for.
const FIELD_WIDTH: f32 = 440.0;

/// The new world screen's name field.
#[derive(Component, Debug, Clone, Copy)]
pub struct NameField;

/// The new world screen's seed field.
#[derive(Component, Debug, Clone, Copy)]
pub struct SeedField;

/// A line on the new world screen saying what went wrong.
#[derive(Component, Debug, Clone, Copy)]
pub struct MenuError;

/// The world a world list entry plays.
#[derive(Component, Debug, Clone)]
pub struct WorldEntry(pub SavedWorld);

/// The world a world list entry's **Delete**, or the delete page's
/// **Delete forever**, is for.
#[derive(Component, Debug, Clone)]
pub struct DeleteEntry(pub SavedWorld);

/// The menus draw through a camera of their own; playing, the player's
/// draws the UI.
fn spawn_menu_camera(mut commands: Commands) {
    commands.spawn((
        Name::new("Menu camera"),
        Camera2d,
        DespawnOnExit(GameState::Menu),
    ));
}

/// The menu's first page: the main menu, or, back from a server, the
/// Multiplayer screen (or why the server went); or, connecting already
/// (`--connect`), how that's going; or, if a world couldn't be opened, or
/// all saved, why.
fn open_first_page(
    mut commands: Commands,
    theme: Res<UiTheme>,
    pages: Query<Entity, With<MenuPage>>,
    mut status: ResMut<ConnectStatus>,
    folder: Option<Res<defaria_core::save::DataFolder>>,
    refused: Option<Res<WorldRefused>>,
    unsaved: Option<Res<WorldUnsaved>>,
) {
    commands.remove_resource::<WorldRefused>();
    commands.remove_resource::<WorldUnsaved>();
    let unsaved = unsaved.as_ref().map(|unsaved| unsaved.0.as_str());
    if let Some(refused) = refused {
        warning::refused_page(&mut commands, &theme, &pages, &refused.0, unsaved);
        return;
    }
    if let Some(unsaved) = unsaved {
        warning::unsaved_page(&mut commands, &theme, &pages, unsaved);
        return;
    }
    let folder = folder.as_deref().map(|folder| folder.0.as_path());
    match &*status {
        ConnectStatus::Idle => main_menu(&mut commands, &theme, &pages),
        ConnectStatus::Playing { .. } => {
            *status = ConnectStatus::Idle;
            multiplayer::servers_page(&mut commands, &theme, &pages, folder);
        }
        status => multiplayer::status_page(&mut commands, &theme, &pages, status),
    }
}

/// The main menu: what to do down the left, over the star chart.
pub fn main_menu(commands: &mut Commands, theme: &UiTheme, pages: &Query<Entity, With<MenuPage>>) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::Main,
        "Defaria",
        |panel, theme| {
            panel
                .spawn((
                    Name::new("Singleplayer"),
                    plain_button(theme, "Singleplayer"),
                ))
                .observe(show_worlds);
            panel
                .spawn((Name::new("Multiplayer"), plain_button(theme, "Multiplayer")))
                .observe(multiplayer::show_servers);
            panel
                .spawn((Name::new("Settings"), plain_button(theme, "Settings")))
                .observe(open_settings);
            panel
                .spawn((Name::new("Quit"), plain_button(theme, "Quit")))
                .observe(quit);
        },
    );
}

/// How long a page has to be open before its buttons take a click, so a
/// quick second click on the button that opened it doesn't land on what's
/// now in its place (**Singleplayer** is where the worlds are listed).
const CLICKS_AFTER: f32 = 0.4;

/// When the page that's open opened, in real time.
#[derive(Resource, Debug, Clone, Copy, Default)]
struct PageOpened(f32);

/// Whether a click on a menu button counts: with the left button (Bevy's
/// buttons take any), once its page has been open a moment.
#[derive(SystemParam)]
pub struct MenuClick<'w> {
    opened: Option<Res<'w, PageOpened>>,
    time: Res<'w, Time<Real>>,
}

impl MenuClick<'_> {
    pub fn counts(&self, click: &PointerClick) -> bool {
        let open_for =
            self.time.elapsed_secs() - self.opened.as_ref().map_or(0.0, |opened| opened.0);
        click.button == PointerButton::Primary && open_for >= CLICKS_AFTER
    }
}

/// Opens the Settings screen, which comes back here.
fn open_settings(
    click: On<PointerClick>,
    menu: MenuClick,
    mut open: OpenSettings,
    pages: Query<Entity, With<MenuPage>>,
) {
    if menu.counts(&click) {
        open.settings(pages);
    }
}

fn quit(click: On<PointerClick>, menu: MenuClick, mut exit: MessageWriter<AppExit>) {
    if menu.counts(&click) {
        exit.write(AppExit::Success);
    }
}

/// Despawns the page that's open, and opens `page`, filled by `fill`: a
/// panel with its `title`, the same size for every page, over the far stars;
/// or the main menu, a list beside the star chart. Returns its root.
fn open_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    page: MenuPage,
    title: &str,
    fill: impl FnOnce(&mut ChildSpawnerCommands, &UiTheme),
) -> Entity {
    for open in pages {
        commands.entity(open).try_despawn();
    }
    commands.queue(|world: &mut World| {
        let now = world.resource::<Time<Real>>().elapsed_secs();
        world.insert_resource(PageOpened(now));
    });
    commands
        .spawn((
            Name::new(format!("Menu: {title}")),
            page,
            DespawnOnExit(GameState::Menu),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|root| {
            if page == MenuPage::Main {
                let chart = StarChart { here: false };
                list_and_chart(root, theme, chart, |list| {
                    list_title(list, theme, title, String::new());
                    fill(list, theme);
                });
                return;
            }
            root.spawn(star_sky(theme));
            panel(root, theme, title, px(PANEL.y), |panel| fill(panel, theme));
        })
        .id()
}

/// Text that wraps rather than widening the panel.
fn wrapped(theme: &UiTheme, text: impl Into<String>) -> impl Bundle {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(theme.text_dim),
        // Paths and the like have words too long for a line.
        TextLayout::linebreak(LineBreak::WordOrCharacter),
        Node {
            max_width: percent(100),
            ..default()
        },
    )
}

/// `text` with its first letter a capital, as a sentence on its own.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn show_worlds(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    theme: Res<UiTheme>,
    folder: Option<Res<WorldsFolder>>,
    pages: Query<Entity, With<MenuPage>>,
) {
    if menu.counts(&click) {
        worlds_page(&mut commands, &theme, &pages, folder.as_deref());
    }
}

/// The world list: each world to play, with its **Delete** beside it.
fn worlds_page(
    commands: &mut Commands,
    theme: &UiTheme,
    pages: &Query<Entity, With<MenuPage>>,
    folder: Option<&WorldsFolder>,
) {
    let worlds = folder.map_or_else(Vec::new, |folder| save::list_worlds(&folder.0));
    open_page(
        commands,
        theme,
        pages,
        MenuPage::Worlds,
        "Singleplayer",
        |panel, theme| {
            let none = worlds.is_empty();
            if none {
                panel.spawn((
                    Text::new("No worlds yet"),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                ));
            }
            let list = list_node();
            scroll_panel(panel, theme, list, 62.0, Name::new("World list"), |list| {
                for world in worlds {
                    world_row(list, theme, world);
                }
            });
            button_row(panel, |row| {
                row.spawn((Name::new("Back"), button(theme, "Back")))
                    .observe(back_to_main);
                let mut new = row.spawn((Name::new("New world"), button(theme, "New world")));
                new.observe(show_new_world);
                if none {
                    new.insert(Prominent);
                }
            });
        },
    );
}

/// A page's list, which takes the room the rest of it leaves, and scrolls.
fn list_node() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(10),
        height: percent(100),
        flex_grow: 1.0,
        ..default()
    }
}

/// A row of a page's list: a button of two lines, its `name` and what's
/// `under` it in small, with `extra` on it, for `beside` to add to. Returns
/// the button.
fn list_row(
    list: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    name: &str,
    under: String,
    extra: impl Bundle,
    beside: impl FnOnce(&mut ChildSpawnerCommands),
) -> Entity {
    let mut entry = Entity::PLACEHOLDER;
    list.spawn(Node {
        column_gap: px(8),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|row| {
        entry = row
            .spawn((extra, button(theme, name)))
            // The second line is a level down, so the button doesn't colour
            // it as its label.
            .insert(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                flex_grow: 1.0,
                border_radius: BorderRadius::all(px(theme.panel_radius)),
                ..button_node(theme)
            })
            .with_children(|entry| {
                entry
                    .spawn((Node::default(), Pickable::IGNORE))
                    .with_child(dim_label(theme, under));
            })
            .id();
        beside(row);
    });
    entry
}

/// A world on the list, which plays it, and its **Delete**.
fn world_row(list: &mut ChildSpawnerCommands, theme: &UiTheme, world: SavedWorld) {
    let since = world.last_played.elapsed().unwrap_or_default();
    let entry = list_row(
        list,
        theme,
        &world.name,
        format!("Played {}", ago(since)),
        (
            Name::new(format!("World: {}", world.name)),
            WorldEntry(world.clone()),
        ),
        |row| {
            row.spawn((
                Name::new(format!("Delete: {}", world.name)),
                DeleteEntry(world.clone()),
                button(theme, "Delete"),
            ))
            .observe(ask_to_delete);
        },
    );
    list.commands().entity(entry).observe(play_world);
}

/// How long ago something `since` ago was, in words: `3 hours ago`.
fn ago(since: Duration) -> String {
    let minutes = since.as_secs() / 60;
    let (count, unit) = match minutes {
        0 => return "just now".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s} ago")
}

/// A world's **Delete**: a page naming it, to be sure. **Delete forever**
/// deletes it; **Cancel** goes back to the list.
fn ask_to_delete(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    theme: Res<UiTheme>,
    pages: Query<Entity, With<MenuPage>>,
    entries: Query<&DeleteEntry>,
) {
    if !menu.counts(&click) {
        return;
    }
    let Ok(DeleteEntry(world)) = entries.get(click.entity) else {
        return;
    };
    let world = world.clone();
    open_page(
        &mut commands,
        &theme,
        &pages,
        MenuPage::DeleteWorld,
        "Delete world",
        |panel, theme| {
            panel.spawn((
                Text::new(format!(
                    "Delete \"{}\" and everything in it?\nThis can't be undone.",
                    world.name
                )),
                theme.text_font(),
                TextColor(theme.text),
            ));
            panel.spawn((
                MenuError,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
            ));
            button_row(panel, |row| {
                row.spawn((Name::new("Cancel"), button(theme, "Cancel")))
                    .observe(show_worlds);
                row.spawn((
                    Name::new("Delete forever"),
                    DeleteEntry(world.clone()),
                    button(theme, "Delete forever"),
                ))
                .observe(delete_world);
            });
        },
    );
}

/// **Delete forever**: deletes the world's folder, and nothing else, and
/// goes back to the list.
fn delete_world(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    theme: Res<UiTheme>,
    folder: Option<Res<WorldsFolder>>,
    pages: Query<Entity, With<MenuPage>>,
    entries: Query<&DeleteEntry>,
    mut errors: Query<&mut Text, With<MenuError>>,
) {
    if !menu.counts(&click) {
        return;
    }
    let Ok(DeleteEntry(world)) = entries.get(click.entity) else {
        return;
    };
    let deleted = match folder.as_deref() {
        Some(folder) => save::delete_world(&folder.0, &world.folder),
        None => Err("there's no worlds folder".into()),
    };
    match deleted {
        Ok(()) => {
            info!("deleted the world {}", world.folder.display());
            worlds_page(&mut commands, &theme, &pages, folder.as_deref());
        }
        Err(error) => {
            error!("{error}");
            for mut text in &mut errors {
                text.0 = format!("Can't delete it: {error}");
            }
        }
    }
}

fn back_to_main(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    theme: Res<UiTheme>,
    pages: Query<Entity, With<MenuPage>>,
) {
    if menu.counts(&click) {
        main_menu(&mut commands, &theme, &pages);
    }
}

fn show_new_world(
    click: On<PointerClick>,
    menu: MenuClick,
    mut commands: Commands,
    theme: Res<UiTheme>,
    pages: Query<Entity, With<MenuPage>>,
) {
    if !menu.counts(&click) {
        return;
    }
    open_page(
        &mut commands,
        &theme,
        &pages,
        MenuPage::NewWorld,
        "New world",
        |panel, theme| {
            let label = |text: &str| {
                (
                    Text::new(text),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                )
            };
            panel.spawn(label("Name"));
            panel.spawn((
                Name::new("Name field"),
                NameField,
                text_field(theme, FIELD_WIDTH, "New World", 40),
            ));
            panel.spawn(label("Seed"));
            panel.spawn((
                Name::new("Seed field"),
                SeedField,
                text_field(theme, FIELD_WIDTH, "Random", 40),
            ));
            panel.spawn((
                MenuError,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
            ));
            button_row(panel, |row| {
                row.spawn((Name::new("Back"), button(theme, "Back")))
                    .observe(show_worlds);
                row.spawn((Name::new("Create"), Prominent, button(theme, "Create")))
                    .observe(create_world);
            });
        },
    );
}

/// A world to play.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub enum ToPlay {
    /// The saved one in this folder.
    Saved(std::path::PathBuf),
    /// One to create.
    New { name: String, seed: u64 },
}

/// Starts playing a world.
#[derive(SystemParam)]
struct PlayWorld<'w, 's> {
    commands: Commands<'w, 's>,
    theme: Res<'w, UiTheme>,
    pages: Query<'w, 's, Entity, With<MenuPage>>,
    content: Res<'w, Content>,
    folder: Option<Res<'w, WorldsFolder>>,
    errors: Query<'w, 's, &'static mut Text, With<MenuError>>,
    next: ResMut<'w, NextState<GameState>>,
}

impl PlayWorld<'_, '_> {
    /// Plays `world`, warning first if some of the mods didn't load.
    fn ask(&mut self, world: ToPlay) {
        if self.content.errors.is_empty() {
            self.play(&world);
        } else {
            let errors = &self.content.errors;
            warning::mod_errors_page(&mut self.commands, &self.theme, &self.pages, errors, world);
        }
    }

    /// Plays `world`, or says on the page why it can't be created.
    fn play(&mut self, world: &ToPlay) {
        let folder = match world {
            ToPlay::Saved(folder) => Ok(folder.clone()),
            ToPlay::New { name, seed } => self.create(name, *seed),
        };
        match folder {
            Ok(folder) => {
                self.commands.insert_resource(WorldFolder(folder));
                self.next.set(GameState::Playing);
            }
            Err(error) => {
                error!("{error}");
                for mut text in &mut self.errors {
                    text.0 = format!("Can't create it: {error}");
                }
            }
        }
    }

    /// Creates a world in the worlds' folder, and returns its own.
    fn create(&self, name: &str, seed: u64) -> Result<std::path::PathBuf, String> {
        let folder = (self.folder.as_ref()).ok_or("there's nowhere to save worlds")?;
        // The first planet loaded, the base game's: the screen doesn't
        // offer others yet.
        let planet =
            (self.content.planets.first()).ok_or("no mod has a planet to put a world on")?;
        save::create_world(&folder.0, name, seed, &planet.id)
    }
}

/// Creates the world the new world screen describes, and plays it.
fn create_world(
    click: On<PointerClick>,
    menu: MenuClick,
    names: Query<&TextField, With<NameField>>,
    seeds: Query<&TextField, With<SeedField>>,
    mut play: PlayWorld,
) {
    if !menu.counts(&click) {
        return;
    }
    let name = names.iter().next().map_or("", |field| field.value.as_str());
    let seed = save::seed_from_text(seeds.iter().next().map_or("", |field| field.value.as_str()));
    play.ask(ToPlay::New {
        name: name.to_owned(),
        seed,
    });
}

/// Plays the world a world list entry names.
fn play_world(
    click: On<PointerClick>,
    menu: MenuClick,
    entries: Query<&WorldEntry>,
    mut play: PlayWorld,
) {
    if menu.counts(&click)
        && let Ok(WorldEntry(world)) = entries.get(click.entity)
    {
        play.ask(ToPlay::Saved(world.folder.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_ago_reads_as_words() {
        let ago = |minutes: u64| super::ago(Duration::from_secs(minutes * 60 + 30));
        assert_eq!(ago(0), "just now");
        assert_eq!(ago(1), "1 minute ago");
        assert_eq!(ago(59), "59 minutes ago");
        assert_eq!(ago(60), "1 hour ago");
        assert_eq!(ago(60 * 24 - 1), "23 hours ago");
        assert_eq!(ago(60 * 24), "1 day ago");
        assert_eq!(ago(60 * 24 * 40), "40 days ago");
    }
}
