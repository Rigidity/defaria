//! The sky behind the pause menu: far stars ([`StarSky`], which the
//! screens opened from it have too), and a chart of the star system the
//! player's in ([`StarChart`]): its star, the orbits round it, and where
//! the player is, with the day and the time and its moons where they are
//! in the sky. The main menu has it too, with nobody in it. The system is
//! mod data (`systems/`, see "Star systems" in `docs/modding.md`); a
//! planet in none has no chart.
//!
//! Two shaders draw them (`assets/shaders/stars.wesl` and
//! `star_chart.wesl`). The chart's is told where everything goes, in the
//! UI's pixels ([`Chart`]), so the words beside it, which are nodes, line
//! up. A planet is its own ground and sea, by the colours of their blocks'
//! textures: there's no art of planets.
//!
//! Without render assets (tests, runs with no GPU) the nodes and words are
//! there all the same, with nothing drawn.

use std::f32::consts::TAU;

use bevy::{
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

use crate::{
    frame::dim_label, pause::FromPauseMenu, sky::SkyClock, ui::UiTheme, voxel_material::BlockTiles,
};
use defaria_core::{
    content::{BlockState, Content, MAX_MOONS, MAX_ORBITS, Planet, Sky, StarSystem},
    day,
};

/// How big the chart is, in the UI's pixels.
pub const SIZE: Vec2 = Vec2::new(880.0, 560.0);
/// How wide the list beside it is; the chart has the rest of the window.
const LIST_WIDTH: f32 = 340.0;
/// How far across the nearest and the furthest orbits reach from the star.
const NEAREST: f32 = 110.0;
const FURTHEST: f32 = 400.0;
/// How far down an orbit reaches, of how far across: they're seen from
/// above and to the side.
const TILT: f32 = 0.6;
const STAR_RADIUS: f32 = 30.0;
/// How big what's on an orbit is, at a `size` of 1, and the planet the
/// player's on.
const RADIUS: f32 = 14.0;
const HERE_RADIUS: f32 = 32.0;
/// How far from its planet the nearest moon is, and the furthest.
const MOONS_FROM: f32 = 12.0;
const MOONS_TO: f32 = 44.0;
/// Between what's on an orbit and the words beside it.
const LABEL_GAP: f32 = 10.0;
/// How wide the words beside a planet are at most: "You are here", bold.
const LABEL_WIDTH: f32 = 124.0;
/// What's above and below each line of them.
const LABEL_PADDING: f32 = 1.0;

pub struct StarChartPlugin;

impl Plugin for StarChartPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            UiMaterialPlugin::<StarsMaterial>::default(),
            UiMaterialPlugin::<ChartMaterial>::default(),
        ))
        .register_type::<StarSky>()
        .register_type::<StarChart>()
        .add_observer(draw_the_stars)
        .add_observer(put_the_stars_behind)
        .add_observer(draw_the_chart)
        .add_systems(Update, (keep_the_chart, tell_the_time));
    }
}

/// Far stars, all over the node. Spawn it with [`star_sky`].
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct StarSky;

/// The chart of the star system the player's in, [`SIZE`] big. It fills
/// itself in as it's spawned.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(Node = chart_node())]
pub struct StarChart {
    /// Whether to show where the player is and when. In the main menu
    /// they're nowhere yet, and it's only the system.
    pub here: bool,
}

/// The words saying the day and the time where the player is.
#[derive(Component, Debug, Clone, Copy)]
struct TimeHere;

fn chart_node() -> Node {
    Node {
        width: px(SIZE.x),
        height: px(SIZE.y),
        flex_shrink: 0.0,
        ..default()
    }
}

/// Fills a screen's `root` with a list down its left, filled by `list`, and
/// the star chart beside it, over the far stars.
pub fn list_and_chart(
    root: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    chart: StarChart,
    list: impl FnOnce(&mut ChildSpawnerCommands),
) {
    root.spawn(star_sky(theme));
    root.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexStart,
            width: px(LIST_WIDTH),
            height: percent(100),
            flex_shrink: 0.0,
            padding: UiRect::axes(px(48), px(64)),
            row_gap: px(4),
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(list);
    root.spawn((
        Node {
            flex_grow: 1.0,
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Pickable::IGNORE,
        children![(chart, Pickable::IGNORE)],
    ));
}

/// The top of a [`list_and_chart`]'s list: its `title`, and `under` it in
/// small, which has its room whether or not there's any.
pub fn list_title(list: &mut ChildSpawnerCommands, theme: &UiTheme, title: &str, under: String) {
    list.spawn((
        Text::new(title),
        theme.name_font(),
        TextColor(theme.text),
        TextLayout::no_wrap(),
    ));
    list.spawn((
        Node {
            width: percent(100),
            height: px(theme.lines(1)),
            margin: UiRect::bottom(px(28)),
            // Too long a line is cut off.
            overflow: Overflow::clip(),
            ..default()
        },
        Pickable::IGNORE,
        children![(dim_label(theme, under), TextLayout::no_wrap())],
    ));
}

/// The far stars behind a screen, filling it. The first of its children,
/// for the rest to be in front.
pub fn star_sky(theme: &UiTheme) -> impl Bundle {
    (
        StarSky,
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: percent(100),
            height: percent(100),
            ..default()
        },
        BackgroundColor(theme.space),
        Pickable::IGNORE,
    )
}

/// `assets/shaders/stars.wesl`.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct StarsMaterial {
    #[uniform(0)]
    stars: Stars,
}

#[derive(ShaderType, Debug, Clone, Copy)]
struct Stars {
    space: Vec4,
    star: Vec4,
}

impl UiMaterial for StarsMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/stars.wesl".into()
    }
}

/// `assets/shaders/star_chart.wesl`.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct ChartMaterial {
    #[uniform(0)]
    chart: Chart,
}

impl UiMaterial for ChartMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/star_chart.wesl".into()
    }
}

/// What the chart's shader is told: must match its `Chart`.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq, Default)]
struct Chart {
    size: Vec2,
    star_radius: f32,
    orbits: u32,
    star: Vec4,
    line: Vec4,
    unknown: Vec4,
    here: Vec4,
    orbit: [Vec4; MAX_ORBITS],
    disc: [Vec4; MAX_ORBITS],
    ground: [Vec4; MAX_ORBITS],
    shore: [Vec4; MAX_ORBITS],
    sea: [Vec4; MAX_ORBITS],
    moon: [Vec4; MAX_MOONS],
    moon_color: [Vec4; MAX_MOONS],
}

/// What's on an orbit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// No planet yet: a dashed ring.
    NoPlanet,
    Planet,
    /// The planet the player's on.
    Here,
}

/// Where an orbit is on the chart, in the UI's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    /// How far it reaches from the star, across and down.
    reach: Vec2,
    /// The middle of what's on it, from the chart's top left.
    at: Vec2,
    radius: f32,
    kind: Kind,
}

/// Where each of `system`'s orbits goes, the player being on planet
/// `here`, if any: evenly spread, the first [`NEAREST`] the star.
fn layout(system: &StarSystem, here: Option<&str>) -> Vec<Placed> {
    let gaps = (system.orbits.len() - 1) as f32;
    let apart = (FURTHEST - NEAREST) / gaps.max(1.0);
    (system.orbits.iter().enumerate())
        .map(|(i, orbit)| {
            let across = if gaps > 0.0 {
                NEAREST + apart * i as f32
            } else {
                (NEAREST + FURTHEST) / 2.0
            };
            let reach = Vec2::new(across, across * TILT);
            let kind = match orbit.planet.as_deref() {
                None => Kind::NoPlanet,
                planet if planet == here => Kind::Here,
                Some(_) => Kind::Planet,
            };
            let radius = match kind {
                Kind::Here => (HERE_RADIUS * orbit.size).clamp(24.0, 40.0),
                // No nearer the next orbit than this.
                _ => (RADIUS * orbit.size).min(apart * 0.4),
            };
            Placed {
                reach,
                at: SIZE / 2.0 + reach * Vec2::from_angle(orbit.at * TAU),
                radius,
                kind,
            }
        })
        .collect()
}

/// The moons of the planet the player's on, round it at `here` on the
/// chart: the middle, the radius and the colour of each, as far round as
/// they are in its sky at `ticks`.
fn moons(sky: &Sky, here: &Placed, ticks: f64) -> Vec<(Vec2, f32, Color)> {
    let moons = &sky.bodies.moons;
    let apart = ((MOONS_TO - MOONS_FROM) / moons.len().max(1) as f32).min(10.0);
    (moons.iter().enumerate())
        .map(|(i, moon)| {
            let from = here.radius + MOONS_FROM + apart * i as f32;
            let turn = sky.moon_turn(moon, ticks) as f32;
            let radius = (moon.body.size.to_degrees().sqrt() * 2.2).clamp(2.0, 6.0);
            let at = here.at + from * Vec2::from_angle(turn * TAU);
            (at, radius, moon.body.color)
        })
        .collect()
}

/// How far from its middle the words beside something go.
fn label_from(placed: &Placed, moons: usize) -> f32 {
    let moons = match placed.kind {
        Kind::Here if moons > 0 => MOONS_FROM + (10.0 * (moons - 1) as f32).min(MOONS_TO),
        _ => 0.0,
    };
    placed.radius + moons + LABEL_GAP
}

/// How tall the two lines beside a planet are.
fn label_height(theme: &UiTheme) -> f32 {
    theme.lines(2) + 4.0 * LABEL_PADDING
}

/// Whether words go to the left of what's at `placed`, `from` its middle:
/// where the chart ends or the star is on its right.
fn label_on_the_left(theme: &UiTheme, placed: &Placed, from: f32) -> bool {
    let height = label_height(theme);
    let right = Rect::from_corners(
        placed.at + Vec2::new(from, -height / 2.0),
        placed.at + Vec2::new(from + LABEL_WIDTH, height / 2.0),
    );
    let star = Rect::from_center_half_size(SIZE / 2.0, Vec2::splat(STAR_RADIUS * 1.5));
    right.max.x > SIZE.x || !right.intersect(star).is_empty()
}

/// Spawns the words beside each orbit's planet: nothing beside a planet
/// that's there to visit but isn't here, since the game doesn't keep where
/// a player's been.
fn label(
    chart: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    placed: &Placed,
    moons: usize,
    time: String,
) {
    if placed.kind == Kind::Planet {
        return;
    }
    let from = label_from(placed, moons);
    let on_the_left = label_on_the_left(theme, placed, from);
    let (left, right) = if on_the_left {
        (auto(), px(SIZE.x - placed.at.x + from))
    } else {
        (px(placed.at.x + from), auto())
    };
    chart
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left,
                right,
                top: px(placed.at.y - label_height(theme) / 2.0),
                height: px(label_height(theme)),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: if on_the_left {
                    AlignItems::FlexEnd
                } else {
                    AlignItems::FlexStart
                },
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|words| {
            let line = |text: String, font: TextFont, color: Color| {
                (
                    Text::new(text),
                    font,
                    TextColor(color),
                    TextLayout::no_wrap(),
                    // Over the orbits that pass behind.
                    BackgroundColor(theme.space),
                    Node {
                        padding: UiRect::axes(px(4), px(LABEL_PADDING)),
                        ..default()
                    },
                    Pickable::IGNORE,
                )
            };
            if placed.kind == Kind::NoPlanet {
                words.spawn(line(
                    "Not visited".into(),
                    theme.text_font(),
                    theme.text_dim,
                ));
                return;
            }
            words.spawn(line(
                "You are here".into(),
                theme.title_font(),
                theme.slot_selected,
            ));
            words.spawn((TimeHere, line(time, theme.text_font(), theme.text)));
        });
}

/// The day and the time on `planet`: only the time where it never changes.
fn time_here(planet: &Planet, clock: &SkyClock) -> String {
    let time = day::clock(clock.time_of_day(&planet.sky));
    match planet.sky.day {
        Some(_) => {
            let day = planet.sky.day_number(clock.ticks_on(&planet.sky) as u64);
            format!("Day {day}, {time}")
        }
        None => time,
    }
}

/// The average colour of `state`'s texture, seen from above. None before
/// the textures have loaded, or for a block with no faces.
fn block_color(content: &Content, tiles: &[Vec<u8>], state: BlockState) -> Option<Color> {
    let faces = &content.state(state).faces;
    let up = (faces.iter()).fold(f32::MIN, |up, face| up.max(face.normal.y));
    let mut sum = Vec4::ZERO;
    for face in faces.iter().filter(|face| face.normal.y > up - 0.01) {
        let texels = tiles.get(face.layer as usize).into_iter();
        for texel in texels.flat_map(|tile| tile.as_chunks::<4>().0) {
            let [r, g, b, a] = *texel;
            let color = Color::srgb_u8(r, g, b).to_linear().to_vec3();
            sum += color.extend(1.0) * (f32::from(a) / 255.0);
        }
    }
    (sum.w > 0.0).then(|| Color::from(LinearRgba::from_vec3(sum.truncate() / sum.w)))
}

/// All the chart's shader needs, of the world as it is. None on a planet
/// in no system.
fn chart(
    shows: StarChart,
    content: &Content,
    tiles: &[Vec<u8>],
    clock: &SkyClock,
    theme: &UiTheme,
) -> Option<Chart> {
    let (here, system) = (content.planet()?, content.star_system()?);
    let on = shows.here.then(|| here.id.clone());
    let linear = |color: Color| color.to_linear().to_vec4();
    let mut chart = Chart {
        size: SIZE,
        star_radius: STAR_RADIUS,
        orbits: system.orbits.len() as u32,
        star: linear(system.star),
        line: linear(theme.orbit),
        unknown: linear(theme.text_dim),
        here: linear(theme.slot_selected),
        ..default()
    };
    for (i, (placed, orbit)) in
        (layout(system, on.as_deref()).iter().zip(&system.orbits)).enumerate()
    {
        chart.orbit[i] = placed.reach.extend(placed.kind as u32 as f32).extend(0.0);
        chart.disc[i] = placed.at.extend(placed.radius).extend(0.0);
        let planet =
            (content.planets.iter()).find(|planet| Some(&planet.id) == orbit.planet.as_ref());
        if let Some(planet) = planet {
            let color =
                |state| linear(block_color(content, tiles, state).unwrap_or(theme.text_dim));
            chart.ground[i] = color(planet.ground.top);
            chart.shore[i] = color(planet.ground.shore);
            chart.sea[i] = color(planet.sea.fluid);
        }
        if placed.kind == Kind::Here {
            let moons = moons(&here.sky, placed, clock.ticks_on(&here.sky));
            for (moon, (at, radius, color)) in moons.into_iter().enumerate() {
                chart.moon[moon] = at.extend(radius).extend(0.0);
                chart.moon_color[moon] = linear(color);
            }
        }
    }
    Some(chart)
}

fn draw_the_stars(
    add: On<Add<StarSky>>,
    mut commands: Commands,
    theme: Res<UiTheme>,
    materials: Option<ResMut<Assets<StarsMaterial>>>,
) {
    if let Some(mut materials) = materials {
        let stars = Stars {
            space: theme.space.to_linear().to_vec4(),
            star: theme.far_star.to_linear().to_vec4(),
        };
        let material = materials.add(StarsMaterial { stars });
        commands.entity(add.entity).insert(MaterialNode(material));
    }
}

/// The screens opened from the pause menu keep its stars.
fn put_the_stars_behind(add: On<Add<FromPauseMenu>>, mut commands: Commands, theme: Res<UiTheme>) {
    let stars = commands.spawn(star_sky(&theme)).id();
    commands.entity(add.entity).insert_children(0, &[stars]);
}

fn draw_the_chart(
    add: On<Add<StarChart>>,
    mut commands: Commands,
    charts: Query<&StarChart>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    tiles: Option<Res<BlockTiles>>,
    clock: Res<SkyClock>,
    materials: Option<ResMut<Assets<ChartMaterial>>>,
) {
    let tiles = tiles.as_ref().map_or(&[][..], |tiles| &tiles.0);
    let (Some(here), Some(system)) = (content.planet(), content.star_system()) else {
        return;
    };
    let Ok(&shows) = charts.get(add.entity) else {
        return;
    };
    let mut entity = commands.entity(add.entity);
    if let Some(mut materials) = materials
        && let Some(chart) = chart(shows, &content, tiles, &clock, &theme)
    {
        entity.insert(MaterialNode(materials.add(ChartMaterial { chart })));
    }
    if !shows.here {
        return;
    }
    entity.with_children(|chart| {
        for placed in layout(system, Some(&here.id)) {
            let time = time_here(here, &clock);
            label(chart, &theme, &placed, here.sky.bodies.moons.len(), time);
        }
    });
}

/// Keeps an open chart as the world is: on a server, time goes on.
fn keep_the_chart(
    content: Res<Content>,
    tiles: Option<Res<BlockTiles>>,
    clock: Res<SkyClock>,
    theme: Res<UiTheme>,
    charts: Query<(&StarChart, &MaterialNode<ChartMaterial>)>,
    materials: Option<ResMut<Assets<ChartMaterial>>>,
) {
    let (Some(tiles), Some(mut materials)) = (tiles, materials) else {
        return;
    };
    for (&shows, node) in &charts {
        if let Some(now) = chart(shows, &content, &tiles.0, &clock, &theme)
            && (materials.get(&node.0)).is_some_and(|material| material.chart != now)
            && let Some(mut material) = materials.get_mut(&node.0)
        {
            material.chart = now;
        }
    }
}

fn tell_the_time(
    content: Res<Content>,
    clock: Res<SkyClock>,
    mut words: Query<&mut Text, With<TimeHere>>,
) {
    for mut text in &mut words {
        if let Some(planet) = content.planet() {
            text.set_if_neq(Text::new(time_here(planet, &clock)));
        }
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{Orbit, block, fixture};

    use super::*;

    fn system(orbits: usize) -> StarSystem {
        StarSystem {
            id: "test:system".into(),
            star: Color::WHITE,
            orbits: (0..orbits)
                .map(|i| Orbit {
                    planet: (i == 1).then(|| "test:here".into()),
                    at: i as f32 / orbits as f32,
                    size: 2.0,
                })
                .collect(),
        }
    }

    /// However many orbits there are, they and what's on them stay on the
    /// chart, clear of the star and in order.
    #[test]
    fn every_orbit_fits_on_the_chart() {
        for count in 1..=MAX_ORBITS {
            let placed = layout(&system(count), Some("test:here"));
            assert_eq!(placed.len(), count);
            let chart = Rect::from_corners(Vec2::ZERO, SIZE);
            for orbit in &placed {
                let disc = Rect::from_center_half_size(orbit.at, Vec2::splat(orbit.radius));
                assert_eq!(disc.intersect(chart), disc, "{count}: {orbit:?}");
                assert!(orbit.reach.y > STAR_RADIUS * 1.4, "{orbit:?}");
            }
            assert!(placed.is_sorted_by(|a, b| a.reach.x < b.reach.x));
        }
    }

    /// Words go to the right, or to the left where there's no room for
    /// them or they'd be over the star.
    #[test]
    fn words_keep_clear_of_the_star_and_the_edge() {
        let at = |x: f32, y: f32| Placed {
            reach: Vec2::ONE,
            at: Vec2::new(x, y),
            radius: 14.0,
            kind: Kind::NoPlanet,
        };
        let theme = UiTheme::default();
        let left = |placed: Placed| label_on_the_left(&theme, &placed, label_from(&placed, 0));
        let middle = SIZE / 2.0;
        assert!(!left(at(middle.x + 100.0, middle.y)));
        assert!(!left(at(60.0, middle.y)));
        assert!(left(at(middle.x - 100.0, middle.y)));
        assert!(left(at(SIZE.x - 50.0, 40.0)));
    }

    /// Moons go round outside their planet, as they do its sky.
    #[test]
    fn moons_go_round_the_planet() {
        let sky = &fixture().planet().unwrap().sky;
        assert!(!sky.bodies.moons.is_empty(), "nothing to see");
        let here = layout(&system(3), Some("test:here"))[1];
        assert_eq!(here.kind, Kind::Here);
        let (first, later) = (moons(sky, &here, 0.0), moons(sky, &here, 5_000.0));
        for ((at, radius, _), (then, ..)) in first.iter().zip(&later) {
            assert!(at.distance(here.at) > here.radius + radius);
            assert!(at.distance(*then) > 1.0, "it's moved");
        }
    }

    /// A block's colour is its top's: turf is green, whatever its sides
    /// are; and nothing before the textures load.
    #[test]
    fn a_planet_is_the_colour_of_its_ground() {
        let content = fixture();
        let state = block("stone");
        assert_eq!(block_color(content, &[], state), None);
        let mut tiles = vec![[0, 0, 0, 255].repeat(256); content.textures.len()];
        for face in &content.state(state).faces {
            if face.normal.y > 0.5 {
                tiles[face.layer as usize] = [255, 0, 0, 255].repeat(256);
            }
        }
        let color = block_color(content, &tiles, state).unwrap().to_srgba();
        assert!(color.red > 0.99 && color.green < 0.01, "{color:?}");
    }
}
