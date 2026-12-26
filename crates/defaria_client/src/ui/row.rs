//! A list's rows, of which one is picked: [`pick_row`] is a row, amber
//! while it's the one ([`PickRow`]) and lighter under the pointer. Whoever
//! spawns one observes its clicks and says which is picked.
//!
//! [`mark`] is a small circle at a row's start, saying where what it names
//! has got to ([`Mark`]).

use bevy::{picking::hover::Hovered, prelude::*};

use super::{UiTheme, UiWidgetSystems};

pub struct RowPlugin;

impl Plugin for RowPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PickRow>()
            .register_type::<Mark>()
            .add_systems(
                PostUpdate,
                (style_rows, style_marks).in_set(UiWidgetSystems),
            );
    }
}

/// How tall a row of one line is.
pub const ROW_HEIGHT: f32 = 32.0;
/// Between a row and the next.
pub const ROW_GAP: f32 = 4.0;
const MARK: f32 = 10.0;

/// A row that can be picked, and whether it is.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
#[require(Hovered)]
pub struct PickRow {
    pub picked: bool,
}

/// Where what a row names has got to, as a circle.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub enum Mark {
    /// Nothing to say: there's no circle, only its room.
    #[default]
    None,
    /// Done: full, in green.
    Done,
    /// To be done: an amber ring.
    Open,
    /// Not yet: a dim ring.
    Later,
    /// New: full, in amber.
    New,
}

/// A row, for its words and icons to be children of, which should let the
/// pointer through (`Pickable::IGNORE`).
pub fn pick_row(theme: &UiTheme) -> impl Bundle {
    (
        PickRow::default(),
        Node {
            min_height: px(ROW_HEIGHT),
            flex_shrink: 0.0,
            column_gap: px(10),
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(px(10)),
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
    )
}

pub fn mark(mark: Mark) -> impl Bundle {
    (
        mark,
        Node {
            width: px(MARK),
            height: px(MARK),
            flex_shrink: 0.0,
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
        Pickable::IGNORE,
    )
}

fn style_rows(
    theme: Res<UiTheme>,
    mut rows: Query<
        (&PickRow, &Hovered, &mut BackgroundColor, &mut BorderColor),
        Or<(Changed<PickRow>, Changed<Hovered>)>,
    >,
) {
    for (row, hovered, mut fill, mut edge) in &mut rows {
        let (background, border) = if row.picked {
            (theme.slot_selected_fill, theme.slot_selected)
        } else if hovered.get() {
            (theme.button_hovered, theme.slot_hovered)
        } else {
            (Color::NONE, Color::NONE)
        };
        fill.set_if_neq(BackgroundColor(background));
        edge.set_if_neq(BorderColor::all(border));
    }
}

fn style_marks(
    theme: Res<UiTheme>,
    mut marks: Query<(&Mark, &mut BackgroundColor, &mut BorderColor), Changed<Mark>>,
) {
    for (mark, mut fill, mut edge) in &mut marks {
        let (inside, ring) = match mark {
            Mark::None => (Color::NONE, Color::NONE),
            Mark::Done => (theme.progress, theme.progress),
            Mark::Open => (Color::NONE, theme.slot_selected),
            Mark::Later => (Color::NONE, theme.slot_edge),
            Mark::New => (theme.slot_selected, theme.slot_selected),
        };
        fill.set_if_neq(BackgroundColor(inside));
        edge.set_if_neq(BorderColor::all(ring));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picked row is amber whether or not the pointer's on it; another
    /// is lit only while it is.
    #[test]
    fn a_picked_row_stands_out() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(RowPlugin);
        let theme = UiTheme::default();
        let row = app.world_mut().spawn(pick_row(&theme)).id();
        let edge = |app: &mut App, picked, hovered| {
            let parts = (PickRow { picked }, Hovered(hovered));
            app.world_mut().entity_mut(row).insert(parts);
            app.update();
            app.world().get::<BorderColor>(row).unwrap().top
        };
        assert_eq!(edge(&mut app, false, false), Color::NONE);
        assert_eq!(edge(&mut app, false, true), theme.slot_hovered);
        assert_eq!(edge(&mut app, true, true), theme.slot_selected);
        assert_eq!(edge(&mut app, true, false), theme.slot_selected);
    }
}
