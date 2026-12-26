//! The main menu, in [`GameState::Menu`]: **Singleplayer** lists the saved
//! worlds in [`WorldsFolder`], the most recently played first, to play,
//! or to delete (each world's **Delete**, then **Delete forever** on the
//! page that asks to be sure);
//! **New world** asks for a name and a seed (a number, or any text, or
//! nothing for a random one) and creates it; **Multiplayer** lists the
//! saved servers, to add, edit and join ([`multiplayer`]); **Quit** quits.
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
    session::{GameState, WorldsFolder},
    ui::{
        TextField, UiScreen, UiTheme, button, button_node, screen::StaysOnEscape, scroll_panel,
        text_field,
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

/// How tall the world list is at most, in logical pixels, before it
/// scrolls: about six worlds.
const WORLD_LIST_HEIGHT: f32 = 270.0;

/// How wide the pages' longer text is at most.
const TEXT_WIDTH: f32 = 420.0;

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

fn main_menu(commands: &mut Commands, theme: &UiTheme, pages: &Query<Entity, With<MenuPage>>) {
    open_page(
        commands,
        theme,
        pages,
        MenuPage::Main,
        "Defaria",
        |panel, theme| {
            panel
                .spawn((Name::new("Singleplayer"), button(theme, "Singleplayer")))
                .observe(show_worlds);
            panel
                .spawn((Name::new("Multiplayer"), button(theme, "Multiplayer")))
                .observe(multiplayer::show_servers);
            panel
                .spawn((Name::new("Quit"), button(theme, "Quit")))
                .observe(quit);
        },
    );
}

/// How long a page has to be open before its buttons take a click, so a
/// quick second click on the button that opened it doesn't land on what's
/// now in its place (the pause menu's **Main menu** is where **Quit**
/// opens, and **Singleplayer** where the worlds are listed).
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

fn quit(click: On<PointerClick>, menu: MenuClick, mut exit: MessageWriter<AppExit>) {
    if menu.counts(&click) {
        exit.write(AppExit::Success);
    }
}

/// Despawns the page that's open, and opens `page`: a panel with its
/// `title`, filled by `fill`. Returns its root.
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
            BackgroundColor(theme.backdrop),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(theme.panel_edge)),
                    border_radius: BorderRadius::all(px(theme.panel_radius)),
                    row_gap: px(10),
                    min_width: px(260),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                panel.spawn((
                    Text::new(title),
                    theme.title_font(),
                    TextColor(theme.text),
                    Node {
                        align_self: AlignSelf::Center,
                        ..default()
                    },
                ));
                fill(panel, theme);
            });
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
            max_width: px(TEXT_WIDTH),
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
            // As many as there are: the list scrolls.
            let list = Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(10),
                max_height: px(WORLD_LIST_HEIGHT),
                flex_grow: 1.0,
                ..default()
            };
            if !none {
                scroll_panel(panel, theme, list, 46.0, Name::new("World list"), |list| {
                    for world in worlds {
                        list.spawn(Node {
                            column_gap: px(10),
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn((
                                Name::new(format!("World: {}", world.name)),
                                WorldEntry(world.clone()),
                                button(theme, world.name.clone()),
                            ))
                            .insert(Node {
                                flex_grow: 1.0,
                                ..button_node(theme)
                            })
                            .observe(play_world);
                            row.spawn((
                                Name::new(format!("Delete: {}", world.name)),
                                DeleteEntry(world.clone()),
                                button(theme, "Delete"),
                            ))
                            .observe(ask_to_delete);
                        });
                    }
                });
            }
            panel
                .spawn((Name::new("New world"), button(theme, "New world")))
                .observe(show_new_world);
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(back_to_main);
        },
    );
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
                Node {
                    max_width: px(360),
                    ..default()
                },
            ));
            panel.spawn((
                MenuError,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
            ));
            // Cancel first, where the cursor is likely to be after
            // clicking **Delete**, so a second click there keeps the world.
            panel
                .spawn((Name::new("Cancel"), button(theme, "Cancel")))
                .observe(show_worlds);
            panel
                .spawn((
                    Name::new("Delete forever"),
                    DeleteEntry(world.clone()),
                    button(theme, "Delete forever"),
                ))
                .observe(delete_world);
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
                text_field(theme, 240.0, "New World", 40),
            ));
            panel.spawn(label("Seed"));
            panel.spawn((
                Name::new("Seed field"),
                SeedField,
                text_field(theme, 240.0, "Random", 40),
            ));
            panel.spawn((
                MenuError,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
            ));
            panel
                .spawn((Name::new("Create"), button(theme, "Create")))
                .observe(create_world);
            panel
                .spawn((Name::new("Back"), button(theme, "Back")))
                .observe(show_worlds);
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
