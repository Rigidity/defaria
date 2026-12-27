//! Sizes and colors every widget shares, so screens look alike and a
//! restyle is one place. The colors come from the mods' theme
//! ([`Theme`], `themes/` in a mod), and [`take_the_theme`] goes on to
//! another as the content's replaced.

use bevy::prelude::*;
use defaria_core::content::{Content, Theme};

use super::Bar;

/// The look of the UI. Widgets read it when they're spawned; the colours
/// that change with state (a slot's frame) are read as they change.
#[derive(Resource, Debug, Clone)]
pub struct UiTheme {
    /// Width and height of an item slot, border included, in logical pixels.
    pub slot_size: f32,
    /// The item icon inside a slot. A multiple of 16, so flat 16-pixel
    /// item icons scale up by a whole number.
    pub icon_size: f32,
    pub slot_border: f32,
    /// Space between neighbouring slots.
    pub slot_gap: f32,
    pub panel_padding: f32,
    /// How round a panel's corners are, and how thick its frame.
    pub panel_radius: f32,
    pub panel_edge: f32,
    /// How round the corners of a picked row in a list are.
    pub row_radius: f32,
    /// How thick the rings around a slot that show a tool's wear and the
    /// like are.
    pub ring: f32,
    /// How wide the moon on a selected slot is, its dark edge included.
    pub moon: f32,
    /// How tall a key's ring is, in a menu's title and hints.
    pub badge: f32,
    /// How tall the badges on a slot are that say its count and its key:
    /// small, so they leave its icon to see.
    pub slot_badge: f32,
    /// Inside a button, left and right; half that above and below.
    pub button_padding: f32,
    /// Inside a text field.
    pub field_padding: f32,
    pub scrollbar_width: f32,
    /// Between a scrolled area and its scrollbar.
    pub scrollbar_gap: f32,
    /// The shortest a scrollbar's thumb gets, however long the content.
    pub scrollbar_min_thumb: f32,
    /// How tall text is: its capitals, in the UI's pixels, which are as
    /// tall in any font ([`super::font`]). There are only these four, and
    /// titles within a menu are the bold cut of the first. It's never
    /// smaller on screen than `scale::LEAST_TEXT`.
    pub text_height: f32,
    /// The numbers on a slot's badges, a little smaller than text, but no
    /// smaller on screen than `scale::LEAST_TEXT` either.
    pub badge_height: f32,
    /// A menu's title.
    pub title_height: f32,
    /// The game's name.
    pub name_height: f32,

    pub panel: Color,
    pub panel_border: Color,
    /// Behind a screen, over the world.
    pub backdrop: Color,
    /// Behind what the HUD says over the world, in [`Self::text`]: the
    /// world shows through too much for dimmer words, which go on
    /// [`Self::panel`].
    pub pod: Color,
    /// Behind the pause menu and the screens from it, and the stars there.
    pub space: Color,
    pub far_star: Color,
    /// The orbits on the star chart.
    pub orbit: Color,
    pub slot: Color,
    pub slot_edge: Color,
    pub slot_hovered: Color,
    /// What's picked: a slot's frame and its moon, a row's frame.
    pub slot_selected: Color,
    pub slot_selected_fill: Color,
    /// Text on something filled with `slot_selected`.
    pub text_on_selected: Color,
    /// The part of a slot's ring that isn't filled.
    pub ring_track: Color,
    pub text: Color,
    pub text_dim: Color,
    pub tooltip: Color,
    pub scrollbar_track: Color,
    pub scrollbar_thumb: Color,
    pub button: Color,
    pub button_edge: Color,
    pub button_hovered: Color,
    pub button_pressed: Color,
    pub field: Color,
    /// A text field's frame while it has the keyboard.
    pub field_focused: Color,
    /// A bar of stored energy.
    pub energy: Color,
    /// A bar of how far along something is.
    pub progress: Color,
    /// Words saying there's enough of something, that some has to be made
    /// first (or to look at something again), and that there isn't.
    pub enough: Color,
    pub made_first: Color,
    pub missing: Color,
    /// The player's health bar, and the flash when they're hurt.
    pub health: Color,
    /// A bar of burning fuel.
    pub fire: Color,
    /// The colours a waypoint may have, which their files number.
    pub waypoints: Vec<Color>,
    /// The markers of the player's gravestones.
    pub grave: Color,
}

impl UiTheme {
    /// The waypoint colour numbered `color`.
    pub fn waypoint_color(&self, color: u8) -> Color {
        self.waypoints[usize::from(color) % self.waypoints.len()]
    }

    /// The look in `theme`'s colours.
    pub fn of(theme: &Theme) -> Self {
        let Theme {
            panel,
            raised,
            sunk,
            picked,
            line,
            faint_line,
            text,
            faint_text,
            accent,
            ..
        } = *theme;
        Self {
            slot_size: 48.0,
            icon_size: 32.0,
            slot_border: 2.0,
            slot_gap: 4.0,
            panel_padding: 14.0,
            panel_radius: 24.0,
            panel_edge: 2.0,
            row_radius: 14.0,
            ring: 3.0,
            moon: 14.0,
            badge: 22.0,
            slot_badge: 16.0,
            button_padding: 12.0,
            field_padding: 6.0,
            scrollbar_width: 6.0,
            scrollbar_gap: 4.0,
            scrollbar_min_thumb: 24.0,
            text_height: 11.25,
            badge_height: 10.75,
            title_height: 18.0,
            name_height: 27.0,

            panel: panel.with_alpha(0.98),
            panel_border: line,
            backdrop: sunk.with_alpha(0.45),
            pod: panel.with_alpha(0.9),
            space: panel,
            far_star: text,
            orbit: faint_line,
            slot: raised.with_alpha(0.85),
            slot_edge: faint_line,
            slot_hovered: text,
            slot_selected: accent,
            slot_selected_fill: picked.with_alpha(0.94),
            text_on_selected: panel,
            ring_track: between(raised, faint_line, 0.45),
            text,
            text_dim: faint_text,
            tooltip: panel.with_alpha(0.97),
            scrollbar_track: faint_line.with_alpha(0.4),
            scrollbar_thumb: faint_text,
            button: raised.with_alpha(0.85),
            button_edge: faint_text,
            button_hovered: between(raised, faint_line, 0.35),
            button_pressed: panel,
            field: sunk.with_alpha(0.63),
            field_focused: accent,
            energy: theme.energy,
            progress: theme.good,
            enough: theme.good,
            made_first: theme.partly,
            missing: theme.bad,
            fire: theme.fire,
            health: theme.health,
            waypoints: theme.waypoints.clone(),
            grave: theme.grave,
        }
    }
}

/// `share` of the way from one colour to another, as they're written.
fn between(from: Color, to: Color, share: f32) -> Color {
    from.to_srgba().mix(&to.to_srgba(), share).into()
}

impl Default for UiTheme {
    /// Plain grey, till the mods' theme is taken.
    fn default() -> Self {
        Self::of(&Theme::default())
    }
}

/// When the theme's taken as the game starts: what spawns in `PreStartup`
/// goes after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThemeSystems;

pub struct ThemePlugin;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        let take = || take_the_theme.run_if(resource_exists_and_changed::<Content>);
        app.init_resource::<UiTheme>()
            .init_resource::<Taken>()
            .add_systems(PreStartup, take().in_set(ThemeSystems))
            .add_systems(PreUpdate, take());
    }
}

/// The theme that [`UiTheme`] is of.
#[derive(Resource, Debug, Default)]
struct Taken(Theme);

/// Goes on to the content's theme. What's on screen (the HUD, which stays
/// from world to world) is recoloured: whatever's in one of the old theme's
/// colours takes the new one's in its place.
fn take_the_theme(
    content: Res<Content>,
    mut taken: ResMut<Taken>,
    mut theme: ResMut<UiTheme>,
    mut fills: Query<&mut BackgroundColor>,
    mut edges: Query<&mut BorderColor>,
    mut texts: Query<&mut TextColor>,
    mut images: Query<&mut ImageNode>,
    mut bars: Query<&mut Bar>,
) {
    let new = content.theme.clone().unwrap_or_default();
    if new == taken.0 {
        return;
    }
    let swaps = swaps(&theme, &UiTheme::of(&new));
    *theme = UiTheme::of(&new);
    taken.0 = new;
    let swap = |color: &mut Color| {
        let now = color.to_srgba();
        let found = (swaps.iter()).find(|(old, _)| old.with_alpha(now.alpha) == now);
        if let Some((_, new)) = found {
            *color = new.with_alpha(now.alpha).into();
        }
    };
    for mut fill in &mut fills {
        swap(&mut fill.0);
    }
    for mut edge in &mut edges {
        let edge = &mut *edge;
        for side in [
            &mut edge.top,
            &mut edge.right,
            &mut edge.bottom,
            &mut edge.left,
        ] {
            swap(side);
        }
    }
    for mut text in &mut texts {
        swap(&mut text.0);
    }
    for mut image in &mut images {
        swap(&mut image.color);
    }
    for mut bar in &mut bars {
        swap(&mut bar.color);
    }
}

/// Each colour of `old`, and what it is in `new`.
fn swaps(old: &UiTheme, new: &UiTheme) -> Vec<(Srgba, Srgba)> {
    let colors = |theme: &UiTheme| {
        [
            theme.panel,
            theme.panel_border,
            theme.backdrop,
            theme.slot,
            theme.slot_edge,
            theme.slot_selected,
            theme.slot_selected_fill,
            theme.ring_track,
            theme.text,
            theme.text_dim,
            theme.button_hovered,
            theme.energy,
            theme.progress,
            theme.made_first,
            theme.missing,
            theme.fire,
            theme.health,
            theme.grave,
        ]
        .map(|color| color.to_srgba())
    };
    colors(old).into_iter().zip(colors(new)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// The mods' theme is taken as the game starts, and another's as the
    /// content's replaced, with what's on screen going to its colours. The
    /// loaded font stays.
    #[test]
    fn the_look_follows_the_contents_theme() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins(ThemePlugin);
        app.update();
        let own = fixture().theme.clone().unwrap();
        assert_eq!(app.world().resource::<UiTheme>().text, own.text);

        let theme = app.world().resource::<UiTheme>().clone();
        let red = Color::srgb_u8(255, 1, 2);
        let node = (app.world_mut())
            .spawn((
                BackgroundColor(theme.pod),
                BorderColor::all(theme.slot_selected),
                TextColor(red),
            ))
            .id();
        let mut other = own;
        other.panel = Color::srgb_u8(1, 60, 3);
        other.accent = Color::srgb_u8(4, 5, 250);
        app.world_mut().resource_mut::<Content>().theme = Some(other.clone());
        app.update();

        let world = app.world();
        let fill = world.get::<BackgroundColor>(node).unwrap().0;
        assert_eq!(fill, other.panel.with_alpha(theme.pod.alpha()));
        let edge = world.get::<BorderColor>(node).unwrap();
        assert_eq!(*edge, BorderColor::all(other.accent));
        let text = world.get::<TextColor>(node).unwrap().0;
        assert_eq!(text, red, "not one of the theme's");
        let theme = world.resource::<UiTheme>();
        assert_eq!(theme.slot_selected, other.accent);
    }

    /// Words can be read in every colour the mods' themes have for them, on
    /// everything they're on: 4.5 to 1, as WCAG asks of text that isn't big.
    #[test]
    fn words_stand_out_from_what_they_are_on() {
        use defaria_core::content::{Content, MODS_DIR};
        let base = Content::load(MODS_DIR).theme.unwrap();
        for own in [base, fixture().theme.clone().unwrap()] {
            let theme = UiTheme::of(&own);
            // See-through ones with the worst behind them, a white sky, as
            // the screen blends them: by light.
            let over = |top: Color, under: Color| {
                let (top, under) = (top.to_linear(), under.to_linear());
                Color::from(under.mix(&top.with_alpha(1.0), top.alpha).with_alpha(1.0))
            };
            let panel = over(theme.panel, Color::WHITE);
            let grounds = [
                ("panel", panel),
                ("tooltip", over(theme.tooltip, Color::WHITE)),
                ("button", over(theme.button, panel)),
                ("hovered", over(theme.button_hovered, panel)),
                ("picked", over(theme.slot_selected_fill, panel)),
                ("field", over(theme.field, panel)),
            ];
            let words = [
                ("text", theme.text),
                ("text_dim", theme.text_dim),
                ("enough", theme.enough),
                ("made_first", theme.made_first),
                ("missing", theme.missing),
            ];
            for (on, ground) in grounds {
                for (which, color) in words {
                    let contrast = contrast(color.to_srgba(), ground.to_srgba());
                    assert!(contrast >= 4.5, "{which} on {on} is {contrast}");
                }
            }
            let on_pod = contrast(
                theme.text.to_srgba(),
                over(theme.pod, Color::WHITE).to_srgba(),
            );
            assert!(on_pod >= 4.5, "text on pods is {on_pod}");
            let on_amber = contrast(
                theme.text_on_selected.to_srgba(),
                theme.slot_selected.to_srgba(),
            );
            assert!(on_amber >= 4.5, "{on_amber}");
        }
    }

    /// WCAG's contrast of two solid colours, from 1 to 21.
    fn contrast(a: Srgba, b: Srgba) -> f32 {
        let light = |color: Srgba| Luminance::luminance(&LinearRgba::from(color)) + 0.05;
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }
}
