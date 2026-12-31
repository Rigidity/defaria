//! The item slot widget: a circle showing an item's icon and, for more
//! than one, how many, on a [`slot_badge`] over its edge. Rings around its edge, filled
//! clockwise from the top, show numbers of the item's ([`SlotRing`]), one
//! inside another when it has several: how much is left of a tool that's
//! worn, green to red; the number of its data an item with a `bar`
//! (`content::ItemBar`) shows; and how full a fluid container is, in the
//! fluid's color. The tooltip says them too. The pointer can hover it (a
//! lighter frame, and the item's name as a tooltip) and click it. A
//! selected slot has an amber frame with a moon on it, and one whose item
//! was taken up with things in it a square mark, down and to the left.
//!
//! Slots don't know what clicking them means: whoever spawns one observes
//! picking's events on it (such as `PointerPress`) and sets its
//! [`ItemSlot`].

use std::{f32::consts::TAU, sync::Arc};

use bevy::{picking::hover::Hovered, prelude::*};

use super::contents::contents_lines;
use super::fluid::{bright_fluid_color, fluid_name, format_fluid};
use super::{ItemIcon, Tooltip, UiTheme, UiWidgetSystems, icon::show_icons};
use defaria_core::{
    content::{BlockState, Content, ItemBar, ItemState},
    durability::Durability,
    fluid_container,
    inventory::{Inventory, ItemStack, packed::Packed},
};

pub struct SlotPlugin;

impl Plugin for SlotPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ItemSlot>()
            .register_type::<OwnTooltip>()
            .register_type::<SlotNameShown>()
            .register_type::<SlotBadge>()
            .add_systems(
                PostUpdate,
                (
                    (show_slot_items, hide_empty_badges).chain(),
                    show_slot_rings,
                    style_slots,
                )
                    .before(show_icons)
                    .in_set(UiWidgetSystems),
            );
    }
}

/// What a slot shows, and whether it's the selected one.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
#[require(Hovered, Tooltip)]
pub struct ItemSlot {
    /// A machine slot’s maximum count for this item and its configured size.
    pub slot_limit: Option<(u32, u32)>,
    pub item: Option<ItemState>,
    /// How many, shown when more than one (or for a dimmed slot).
    pub count: u32,
    pub selected: bool,
    /// Faded: none of the item is there, such as a hotbar slot whose item
    /// ran out.
    pub dimmed: bool,
    /// Faded like a dimmed slot, but showing its count as usual: something
    /// out of reach, such as a recipe the player can't make.
    pub faded: bool,
    /// What's being dragged doesn't go in it: it's faded, empty or not, and
    /// doesn't light up under the pointer.
    pub refuses: bool,
    /// For a fluid container, what it holds.
    pub fluid: Option<SlotFluid>,
    /// For a tool that wears, how much is left.
    pub durability: Option<Durability>,
    /// For an item with a `bar`, the number it shows.
    pub number: Option<f32>,
    /// For one with what its block held in it, that: a mark on the slot
    /// says so, and the tooltip what.
    pub packed: Option<Arc<Packed>>,
    /// For an item no loaded mod defines, its name as it was saved
    /// ([`ItemData::missing_name`]).
    pub missing: Option<String>,
    /// A last line for the tooltip: why it can't go where a click would put
    /// it.
    pub note: Option<String>,
}

/// What a fluid container in a slot holds, to show.
#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlotFluid {
    /// The fluid's block, or `None` for an empty container.
    pub fluid: Option<BlockState>,
    /// In thousandths of a block, as fluid is counted.
    pub amount: u64,
    pub capacity: u64,
}

impl SlotFluid {
    /// How full, from 0 to 1.
    pub fn fraction(self) -> f32 {
        if self.capacity == 0 {
            0.0
        } else {
            (self.amount as f64 / self.capacity as f64).min(1.0) as f32
        }
    }

    /// The tooltip's line for it: the fluid and how much.
    pub fn describe(self, content: &Content) -> String {
        let name = self.fluid.map_or_else(
            || "Empty".to_owned(),
            |fluid| fluid_name(content, &content.block_of(fluid).id),
        );
        format!(
            "{name}: {} of {}",
            format_fluid(self.amount),
            format_fluid(self.capacity)
        )
    }
}

impl ItemSlot {
    /// A slot showing one `item`, with no count.
    pub fn item(item: ItemState) -> Self {
        Self {
            item: Some(item),
            count: 1,
            ..default()
        }
    }
}

/// A slot whose tooltip whoever spawned it writes, rather than the item's
/// name (a recipe's, saying what it takes).
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct OwnTooltip;

/// Spawned with a name beside its icon. Only show a tooltip if it adds
/// information, so a name alone never covers the next choice.
#[derive(Component, Reflect)]
#[reflect(Component)]
pub(crate) struct SlotNameShown;

/// The icon inside an [`ItemSlot`].
#[derive(Component, Debug, Clone, Copy)]
struct SlotIcon;

/// The count on an [`ItemSlot`]'s edge, on a [`slot_badge`].
#[derive(Component, Debug, Clone, Copy)]
struct SlotCount;

/// The moon on a selected [`ItemSlot`]'s frame.
#[derive(Component, Debug, Clone, Copy)]
struct SlotMoon;

/// The mark on an [`ItemSlot`] whose item has something packed in it.
#[derive(Component, Debug, Clone, Copy)]
struct SlotLoaded;

/// How many kinds of item a tooltip lists of those in another.
const KINDS_LISTED: usize = 6;

/// A ring around an [`ItemSlot`]'s edge, hidden until there's something to
/// show. In the order they go, from the slot's edge inward: a slot that
/// shows several has them side by side.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum SlotRing {
    /// How much is left of a tool that's worn.
    Wear,
    /// A number of its item's data ([`ItemBar`]).
    Number,
    /// How full a fluid container is.
    Fluid,
}

/// A worn tool's ring's color: green when new, through yellow, to red.
pub fn wear_color(durability: Durability) -> Color {
    let hue = durability.fraction().clamp(0.0, 1.0) * 120.0;
    Color::hsl(hue, 0.8, 0.45)
}

/// The tooltip's line for a tool that wears, or a part of one: `part` is what
/// the tool's called that can be changed for one that isn't broken.
pub fn durability_text(durability: Durability, part: Option<&str>) -> String {
    if durability.is_broken() {
        return match part {
            Some(part) => format!("Broken: mend it, or change its {part}"),
            None => "Broken: mend it to use it again".to_owned(),
        };
    }
    let (left, most) = durability.uses();
    format!("Durability: {left} of {most}")
}

pub fn charge_text(cell: defaria_core::portable::Cell) -> String {
    let capacity = f64::from(cell.capacity) / 1000.;
    if cell.charge < 100 {
        format!("{} J / {capacity:.1} kJ", cell.charge)
    } else {
        format!("{:.1} / {capacity:.1} kJ", f64::from(cell.charge) / 1000.)
    }
}

pub fn cell_description(cell: defaria_core::portable::Cell) -> String {
    let state = if cell.life.is_broken() {
        "Broken"
    } else if cell.charge == 0 {
        "Empty"
    } else {
        "Charge"
    };
    format!(
        "{state} · {} · {:.1}% health",
        charge_text(cell),
        cell.life.fraction() * 100.
    )
}

/// The number of its data that `stack`'s item shows a bar of, if it has
/// one.
pub fn slot_number(content: &Content, stack: &ItemStack) -> Option<f32> {
    if let Some(cell) = defaria_core::portable::Cell::read(content, stack) {
        return Some(cell.charge as f32);
    }
    let bar = content.item_of(stack.item)?.bar.as_ref()?;
    let value = stack.data.table(content, stack.item)?.get(&bar.data)?;
    // A script can divide by zero.
    (value.as_number().map(|number| number as f32)).filter(|number| number.is_finite())
}

/// The tooltip's line for an item's bar at `number`, to a tenth.
pub fn bar_text(bar: &ItemBar, number: f32) -> String {
    let short = |value: f32| {
        let text = format!("{value:.1}");
        text.trim_end_matches(".0").to_owned()
    };
    format!("{}: {} of {}", bar.name, short(number), short(bar.max))
}

/// Text showing how many: nothing for one or none, and short for big numbers
/// (`12k`, `4.1M`), to fit a slot's corner.
pub fn count_text(count: u32) -> String {
    fn short(value: f64, unit: &str) -> String {
        if value < 10.0 {
            let text = format!("{:.1}", (value * 10.0).floor() / 10.0);
            format!("{}{unit}", text.trim_end_matches(".0"))
        } else {
            format!("{}{unit}", value.floor())
        }
    }
    match count {
        0 | 1 => String::new(),
        2..10_000 => count.to_string(),
        10_000..1_000_000 => short(f64::from(count) / 1000.0, "k"),
        _ => short(f64::from(count) / 1_000_000.0, "M"),
    }
}

/// An item slot, ready to spawn.
pub fn item_slot(theme: &UiTheme, slot: ItemSlot) -> impl Bundle {
    item_slot_hanging(theme, slot, 0.0)
}

/// An [`item_slot`] whose count hangs `out` past its corner, clear of more of
/// the icon: for where there's room around it (a list would cut it off).
pub fn item_slot_hanging(theme: &UiTheme, slot: ItemSlot, out: f32) -> impl Bundle {
    let (item, count) = (slot.item, slot.count);
    (
        slot,
        Node {
            width: px(theme.slot_size),
            height: px(theme.slot_size),
            border: UiRect::all(px(theme.slot_border)),
            border_radius: BorderRadius::MAX,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(theme.slot),
        BorderColor::all(theme.slot_edge),
        children![
            (
                SlotIcon,
                ItemIcon(item),
                // Picking finds the slot itself.
                Pickable::IGNORE,
                Node {
                    width: px(theme.icon_size),
                    height: px(theme.icon_size),
                    ..default()
                },
            ),
            slot_badge(
                theme,
                UiRect {
                    right: px(-theme.slot_border - out),
                    bottom: px(-theme.slot_border - out),
                    ..UiRect::all(auto())
                },
                SlotCount,
                count_text(count),
                theme.text,
            ),
            slot_ring(SlotRing::Wear),
            slot_ring(SlotRing::Number),
            slot_ring(SlotRing::Fluid),
            slot_moon(theme),
            slot_loaded(theme),
        ],
    )
}

/// Something short on a slot's edge, such as how many it holds, on a solid
/// badge: over the edge itself, and whatever's behind the slot, it couldn't
/// be read. `at` is how far from the slot's sides it is, inside its border,
/// and `marker` goes on the text. It's hidden while it says nothing
/// ([`hide_empty_badges`]).
pub fn slot_badge(
    theme: &UiTheme,
    at: UiRect,
    marker: impl Bundle,
    text: impl Into<String>,
    color: Color,
) -> impl Bundle {
    (
        SlotBadge,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            left: at.left,
            right: at.right,
            top: at.top,
            bottom: at.bottom,
            // Round for one digit, and longer for more.
            min_width: px(theme.slot_badge),
            height: px(theme.slot_badge),
            padding: UiRect::horizontal(px(theme.slot_badge / 4.0)),
            border_radius: BorderRadius::MAX,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(theme.panel.with_alpha(1.0)),
        // Over the rings and the icon.
        ZIndex(1),
        Pickable::IGNORE,
        children![(
            marker,
            Text::new(text),
            TextLayout::no_wrap(),
            theme.badge_font(),
            TextColor(color),
            Pickable::IGNORE,
        )],
    )
}

/// A [`slot_badge`].
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct SlotBadge;

fn hide_empty_badges(
    texts: Query<(&Text, &ChildOf), Changed<Text>>,
    mut badges: Query<&mut Node, With<SlotBadge>>,
) {
    for (text, badge) in &texts {
        let Ok(mut node) = badges.get_mut(badge.parent()) else {
            continue;
        };
        let display = if text.0.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
        if node.display != display {
            node.display = display;
        }
    }
}

/// One of a slot's rings, hidden.
fn slot_ring(ring: SlotRing) -> impl Bundle {
    (
        ring,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BorderGradient::default(),
        Pickable::IGNORE,
    )
}

/// The moon a selected slot has on its frame, up and to the right, hidden.
fn slot_moon(theme: &UiTheme) -> impl Bundle {
    // Within the slot, so a scrolled list doesn't cut it off.
    let at = px(-theme.slot_border);
    (
        SlotMoon,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            right: at,
            top: at,
            width: px(theme.moon),
            height: px(theme.moon),
            border: UiRect::all(px(theme.slot_border)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(theme.slot_selected),
        BorderColor::all(theme.panel),
        ZIndex(1),
        Pickable::IGNORE,
    )
}

/// The mark on a slot whose item has something in it, down and to the left,
/// hidden.
fn slot_loaded(theme: &UiTheme) -> impl Bundle {
    let at = px(-theme.slot_border);
    (
        SlotLoaded,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            left: at,
            bottom: at,
            width: px(theme.moon),
            height: px(theme.moon),
            border: UiRect::all(px(theme.slot_border)),
            border_radius: BorderRadius::all(px(theme.slot_border * 2.0)),
            ..default()
        },
        BackgroundColor(theme.text),
        BorderColor::all(theme.panel),
        ZIndex(1),
        Pickable::IGNORE,
    )
}

/// A ring's border, `fraction` of the way around from the top in `color`
/// and the rest in `track`.
fn ring_gradient(fraction: f32, color: Color, track: Color) -> BorderGradient {
    let end = fraction.clamp(0.0, 1.0) * TAU;
    ConicGradient::new(
        UiPosition::CENTER,
        vec![
            AngularColorStop::new(color, 0.0),
            AngularColorStop::new(color, end),
            AngularColorStop::new(track, end),
            AngularColorStop::new(track, TAU),
        ],
    )
    .into()
}

/// Passes each changed slot's item to its icon, count and tooltip.
fn show_slot_items(
    content: Res<Content>,
    mut slots: Query<
        (
            &ItemSlot,
            &Children,
            &mut Tooltip,
            Has<OwnTooltip>,
            Has<SlotNameShown>,
        ),
        Changed<ItemSlot>,
    >,
    mut icons: Query<&mut ItemIcon, With<SlotIcon>>,
    badges: Query<&Children, With<SlotBadge>>,
    mut counts: Query<&mut Text, With<SlotCount>>,
) {
    for (slot, children, mut tooltip, own, named) in &mut slots {
        // Its name, property values and description.
        let mut text = match &slot.missing {
            Some(name) => missing_text(name),
            None => (slot.item)
                .and_then(|item| content.item_tooltip(item))
                .unwrap_or_default(),
        };
        let item_text_len = text.len();
        if let Some(fluid) = slot.fluid.filter(|_| slot.item.is_some()) {
            text = format!("{text}\n{}", fluid.describe(&content));
        }
        if let Some((cap, weight)) = slot.slot_limit {
            let label = if slot.count >= cap { "Full" } else { "Limit" };
            text.push_str(&format!("\n{label} at {cap}"));
            if cap < weight {
                text.push_str(&format!(" · weight limit {weight}"));
            }
        }
        if let Some(durability) = slot.durability.filter(|_| slot.item.is_some()) {
            let part = (slot.item)
                .and_then(|item| content.part_name(item, content.wearing_part(item)?))
                .map(|name| name.to_lowercase());
            let condition = slot
                .item
                .and_then(|item| {
                    defaria_core::portable::Cell::at(
                        &content,
                        item,
                        durability,
                        slot.number.unwrap_or_default() as u32,
                    )
                })
                .map_or_else(
                    || durability_text(durability, part.as_deref()),
                    cell_description,
                );
            text = format!("{text}\n{condition}");
        }
        if let Some((bar, number)) = shown_number(&content, slot) {
            text = format!("{text}\n{}", bar_text(bar, number));
        }
        if let Some(packed) = &slot.packed {
            for line in contents_lines(&content, &packed.about, KINDS_LISTED) {
                text = format!("{text}\n{line}");
            }
        }
        if let Some(note) = &slot.note {
            text = match text.is_empty() {
                true => note.clone(),
                false => format!("{text}\n{note}"),
            };
        }
        // The palette already includes the item's properties in its name.
        // Keep the full tooltip for descriptions and extra slot details.
        if named
            && text.len() == item_text_len
            && slot
                .item
                .is_some_and(|item| content.item_about(item).is_none())
        {
            text.clear();
        }
        if !own && tooltip.0 != text {
            tooltip.0 = text;
        }
        for &child in children {
            if let Ok(mut icon) = icons.get_mut(child) {
                icon.set_if_neq(ItemIcon(slot.item));
            }
            let badge = badges.get(child).ok().and_then(|badge| badge.first());
            if let Some(Ok(mut text)) = badge.map(|&count| counts.get_mut(count)) {
                // A dimmed slot shows its 0.
                let count = if slot.dimmed {
                    slot.count.to_string()
                } else {
                    count_text(slot.count)
                };
                if text.0 != count {
                    text.0 = count;
                }
            }
        }
    }
}

/// The bar a slot's item has, and the number it shows, if it shows one.
fn shown_number<'a>(content: &'a Content, slot: &ItemSlot) -> Option<(&'a ItemBar, f32)> {
    let bar = content.item_of(slot.item?)?.bar.as_ref()?;
    Some((bar, slot.number?))
}

impl SlotRing {
    /// How far around this ring of `slot`'s goes, and in what color, if
    /// it shows.
    fn shown(self, content: &Content, slot: &ItemSlot) -> Option<(f32, Color)> {
        slot.item?;
        match self {
            // Only once it's worn, as a new tool needs none. Broken, it's
            // red all round.
            Self::Wear => (slot.durability)
                .filter(|durability| durability.is_worn())
                .map(|worn| match worn.is_broken() {
                    true => (1.0, wear_color(worn)),
                    false => (worn.fraction(), wear_color(worn)),
                }),
            Self::Number => {
                shown_number(content, slot).map(|(bar, number)| (number / bar.max, bar.color))
            }
            Self::Fluid => (slot.fluid)
                .map(|fluid| (fluid.fraction(), bright_fluid_color(content, fluid.fluid))),
        }
    }
}

/// Shows each changed slot's rings, the first at its edge and each other
/// just inside the one before.
fn show_slot_rings(
    content: Res<Content>,
    theme: Res<UiTheme>,
    slots: Query<(&ItemSlot, &Children), Changed<ItemSlot>>,
    mut rings: Query<(&SlotRing, &mut Node, &mut BorderGradient)>,
) {
    for (slot, children) in &slots {
        // Over the slot's frame, which children are placed inside.
        let mut inset = -theme.slot_border;
        for &child in children {
            let Ok((ring, mut node, mut gradient)) = rings.get_mut(child) else {
                continue;
            };
            let Some((fraction, color)) = ring.shown(&content, slot) else {
                if node.display != Display::None {
                    node.display = Display::None;
                }
                continue;
            };
            let wanted = Node {
                display: Display::Flex,
                position_type: PositionType::Absolute,
                left: px(inset),
                right: px(inset),
                top: px(inset),
                bottom: px(inset),
                border: UiRect::all(px(theme.ring)),
                border_radius: BorderRadius::MAX,
                ..default()
            };
            if *node != wanted {
                *node = wanted;
            }
            gradient.set_if_neq(ring_gradient(fraction, color, theme.ring_track));
            inset += theme.ring;
        }
    }
}

/// How much of a dimmed or faded slot's icon shows: enough to tell iron from
/// stone by, with the slot around it hollow to say it's out of reach.
const FADED_ICON: f32 = 0.5;
/// How much of its frame does.
const FADED_EDGE: f32 = 0.3;

/// The frame and what's in it (amber with a moon when selected, light
/// while hovered, hollow with a faint edge while dimmed or faded), and the
/// icon: see-through while dimmed or faded, and invisible with no item.
fn style_slots(
    theme: Res<UiTheme>,
    mut slots: Query<(
        &ItemSlot,
        &Hovered,
        &mut BorderColor,
        &mut BackgroundColor,
        &Children,
    )>,
    mut icons: Query<&mut ImageNode, With<SlotIcon>>,
    mut moons: Query<&mut Node, With<SlotMoon>>,
    mut marks: Query<&mut Node, (With<SlotLoaded>, Without<SlotMoon>)>,
) {
    for (slot, hovered, mut border, mut background, children) in &mut slots {
        // No item: nothing at all. An image node without an image draws a
        // white box, so it has to be see-through.
        let faded = slot.refuses || slot.item.is_some() && (slot.dimmed || slot.faded);
        let broken = slot.durability.is_some_and(Durability::is_broken);
        let tint = match (slot.item, faded) {
            (None, _) => Color::NONE,
            (Some(_), true) => Color::WHITE.with_alpha(FADED_ICON),
            // A broken tool's is reddened.
            (Some(_), false) if broken => Color::WHITE.mix(&theme.missing, 0.6),
            (Some(_), false) => Color::WHITE,
        };
        for &child in children {
            if let Ok(mut icon) = icons.get_mut(child)
                && icon.color != tint
            {
                icon.color = tint;
            }
            let moon = if slot.selected {
                Display::Flex
            } else {
                Display::None
            };
            if let Ok(mut node) = moons.get_mut(child)
                && node.display != moon
            {
                node.display = moon;
            }
            let mark = match slot.packed {
                Some(_) => Display::Flex,
                None => Display::None,
            };
            if let Ok(mut node) = marks.get_mut(child)
                && node.display != mark
            {
                node.display = mark;
            }
        }
        let (edge, fill) = if slot.selected {
            (theme.slot_selected, theme.slot_selected_fill)
        } else if hovered.get() && !slot.refuses {
            (theme.slot_hovered, theme.button_hovered)
        } else if faded {
            (theme.slot_edge.with_alpha(FADED_EDGE), theme.slot)
        } else {
            (theme.slot_edge, theme.slot)
        };
        let fill = if faded { Color::NONE } else { fill };
        border.set_if_neq(BorderColor::all(edge));
        background.set_if_neq(BackgroundColor(fill));
    }
}

/// The tooltip of an item no loaded mod defines, saved as `name`.
fn missing_text(name: &str) -> String {
    format!("Missing item\n{name}\nKept as it was until a mod that has it loads")
}

/// What a slot showing `stack` shows of its fluid: `None` if it isn't a
/// fluid container.
pub fn slot_fluid(content: &Content, stack: &ItemStack) -> Option<SlotFluid> {
    let capacity = fluid_container::capacity(content, stack.item)?;
    let held = stack.data.fluid.as_ref();
    Some(SlotFluid {
        fluid: held.and_then(|held| content.default_state(&held.fluid)),
        amount: held.map_or(0, |held| held.amount),
        capacity,
    })
}

/// What a hotbar slot naming the container `item` shows of its fluid: all
/// the inventory's containers of it together, how much they hold of how
/// much they could, in the color of the first fluid among them. `None` if
/// it isn't a fluid container.
pub fn hotbar_fluid(
    content: &Content,
    inventory: &Inventory,
    item: ItemState,
) -> Option<SlotFluid> {
    let capacity = fluid_container::capacity(content, item)?;
    let mine = inventory
        .entries()
        .iter()
        .filter(|stack| stack.item == item);
    let mut shown = SlotFluid::default();
    for stack in mine {
        let count = stack.count as u64;
        shown.capacity = shown
            .capacity
            .saturating_add(capacity.saturating_mul(count));
        if let Some(held) = &stack.data.fluid {
            shown.amount = shown
                .amount
                .saturating_add(held.amount.saturating_mul(count));
            shown.fluid = shown.fluid.or_else(|| content.default_state(&held.fluid));
        }
    }
    Some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_fit_a_corner() {
        let shown: Vec<String> = [0, 1, 2, 9999, 10_000, 12_345, 999_999, 1_000_000, 4_150_000]
            .into_iter()
            .map(count_text)
            .collect();
        assert_eq!(
            shown,
            ["", "", "2", "9999", "10k", "12k", "999k", "1M", "4.1M"]
        );
    }
    use defaria_core::content::fixture;

    #[test]
    fn a_slot_shows_its_item_and_names_it() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let theme = UiTheme::default();
        let stone = fixture().default_item("fixture:stone");
        let slot = app
            .world_mut()
            .spawn(item_slot(&theme, ItemSlot::default()))
            .id();
        app.update();
        let icon = app.world().get::<Children>(slot).unwrap()[0];
        let tint = |app: &App| app.world().get::<ImageNode>(icon).unwrap().color;
        assert_eq!(app.world().get::<ItemIcon>(icon), Some(&ItemIcon(None)));
        // Empty: nothing drawn, not a white box.
        assert_eq!(tint(&app), Color::NONE);

        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().item = stone;
        app.update();
        assert_eq!(app.world().get::<ItemIcon>(icon), Some(&ItemIcon(stone)));
        // Its name, which already says its rock.
        assert_eq!(app.world().get::<Tooltip>(slot).unwrap().0, "Stone");
        assert_eq!(tint(&app), Color::WHITE);
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().dimmed = true;
        app.update();
        assert_eq!(tint(&app), Color::WHITE.with_alpha(FADED_ICON));
        let fill = |app: &App| app.world().get::<BackgroundColor>(slot).unwrap().0;
        assert_eq!(fill(&app), Color::NONE, "hollow");
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().selected = true;
        app.update();
        assert_eq!(fill(&app), Color::NONE, "picked too");
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().selected = false;
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().dimmed = false;
        app.update();
        assert_eq!(fill(&app), theme.slot);
        // Emptied again: hidden again.
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().item = None;
        app.update();
        assert_eq!(tint(&app), Color::NONE);
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().item = stone;

        // Selected and hovered: the selection shows.
        let mut entity = app.world_mut().entity_mut(slot);
        entity.insert(Hovered(true));
        entity.get_mut::<ItemSlot>().unwrap().selected = true;
        app.update();
        assert_eq!(
            *app.world().get::<BorderColor>(slot).unwrap(),
            BorderColor::all(theme.slot_selected)
        );
        let moon = |app: &mut App| {
            let mut moons = app.world_mut().query_filtered::<&Node, With<SlotMoon>>();
            moons.single(app.world()).unwrap().display
        };
        assert_eq!(moon(&mut app), Display::Flex);
        // The count's badge shows only while there's one to say.
        let badge = |app: &mut App, count| {
            app.world_mut().get_mut::<ItemSlot>(slot).unwrap().count = count;
            app.update();
            let mut badges = app.world_mut().query_filtered::<&Node, With<SlotBadge>>();
            badges.single(app.world()).unwrap().display
        };
        assert_eq!(badge(&mut app, 12), Display::Flex);
        assert_eq!(badge(&mut app, 1), Display::None);
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().selected = false;
        app.update();
        assert_eq!(
            *app.world().get::<BorderColor>(slot).unwrap(),
            BorderColor::all(theme.slot_hovered)
        );
        assert_eq!(moon(&mut app), Display::None);
    }

    #[test]
    fn a_named_slot_only_shows_a_tooltip_for_extra_information() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let stone = fixture().default_item("fixture:stone").unwrap();
        let slot = app
            .world_mut()
            .spawn((
                item_slot(&UiTheme::default(), ItemSlot::item(stone)),
                SlotNameShown,
            ))
            .id();
        app.update();
        assert!(app.world().get::<Tooltip>(slot).unwrap().0.is_empty());
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().note = Some("Heavy".to_owned());
        app.update();
        assert_eq!(app.world().get::<Tooltip>(slot).unwrap().0, "Stone\nHeavy");

        // A handle alone adds nothing, but the pickaxe has a description too.
        for (id, empty) in [("fixture:wrench", true), ("fixture:pickaxe", false)] {
            let item = fixture().default_item(id).unwrap();
            *app.world_mut().get_mut::<ItemSlot>(slot).unwrap() = ItemSlot::item(item);
            app.update();
            assert_eq!(
                app.world().get::<Tooltip>(slot).unwrap().0.is_empty(),
                empty
            );
        }
    }
}

#[cfg(test)]
mod ring_tests {
    use super::super::icon::{IconPlugin, ItemIcons};
    use super::*;
    use defaria_core::{
        block_entity::Value,
        content::{block, fixture},
    };

    /// Where `slot`'s `ring` is, in from the slot's edge, how far around
    /// it goes and in what color, if it shows.
    fn ring_of(app: &App, slot: Entity, ring: SlotRing) -> Option<(f32, f32, Color)> {
        let world = app.world();
        let children = world.get::<Children>(slot).unwrap();
        let entity = (children.iter())
            .find(|&child| world.get::<SlotRing>(child) == Some(&ring))
            .unwrap();
        let node = world.get::<Node>(entity).unwrap();
        if node.display == Display::None {
            return None;
        }
        let Val::Px(left) = node.left else {
            panic!("placed in pixels");
        };
        let Gradient::Conic(gradient) = &world.get::<BorderGradient>(entity).unwrap().0[0] else {
            panic!("drawn around the slot");
        };
        let filled = gradient.stops[1];
        let edge = UiTheme::default().slot_border;
        Some((left + edge, filled.angle.unwrap() / TAU, filled.color))
    }

    /// A fluid container's slot shows a ring as far around as it's full,
    /// and says what it holds in its tooltip; other items show none.
    #[test]
    fn a_containers_slot_shows_its_fluid() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let theme = UiTheme::default();
        let bucket = fixture().default_item("fixture:bucket").unwrap();
        let slot = app
            .world_mut()
            .spawn(item_slot(&theme, ItemSlot::item(bucket)))
            .id();
        app.update();
        let shown = |app: &App| ring_of(app, slot, SlotRing::Fluid);
        assert_eq!(shown(&app), None);
        assert_eq!(app.world().get::<Tooltip>(slot).unwrap().0, "Bucket");

        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().fluid = Some(SlotFluid {
            fluid: Some(block("water")),
            amount: 500,
            capacity: 1000,
        });
        app.update();
        assert_eq!(shown(&app).unwrap().1, 0.5);
        assert_eq!(
            app.world().get::<Tooltip>(slot).unwrap().0,
            "Bucket\nWater: 500 L of 1,000 L"
        );

        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().fluid = None;
        app.update();
        assert_eq!(shown(&app), None);
        assert_eq!(app.world().get::<Tooltip>(slot).unwrap().0, "Bucket");
    }

    /// An item no loaded mod defines shows a picture of its own and says
    /// which it was.
    #[test]
    fn a_missing_item_says_what_it_was() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins((SlotPlugin, IconPlugin));
        let missing = ItemSlot {
            missing: Some("gone:drill[head=gone:tin]".into()),
            ..ItemSlot::item(ItemState::MISSING)
        };
        let slot = app
            .world_mut()
            .spawn(item_slot(&UiTheme::default(), missing))
            .id();
        app.update();
        let tooltip = &app.world().get::<Tooltip>(slot).unwrap().0;
        assert!(tooltip.contains("gone:drill[head=gone:tin]"), "{tooltip}");
        let icons = app.world().resource::<ItemIcons>();
        let icon = icons.get(ItemState::MISSING).unwrap().clone();
        assert!(!icons.0.contains(&icon));
        let mut shown = app.world_mut().query::<(&ItemIcon, &ImageNode)>();
        assert!(shown.iter(app.world()).any(|(_, node)| node.image == icon));
    }

    /// A tool's tooltip tells its versions apart: its name (which gives
    /// its head), the material of its other parts, and its description.
    #[test]
    fn a_tools_tooltip_lists_its_materials() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let theme = UiTheme::default();
        let pickaxe = fixture().item("fixture:pickaxe").unwrap();
        let birch_handle = pickaxe
            .state(&[("head", "fixture:stone"), ("handle", "fixture:birch")])
            .unwrap();
        let slot = app
            .world_mut()
            .spawn(item_slot(&theme, ItemSlot::item(birch_handle)))
            .id();
        app.update();
        assert_eq!(
            app.world().get::<Tooltip>(slot).unwrap().0,
            "Stone Pickaxe\nHandle: Birch\nFor breaking rock."
        );
    }

    /// A tool that wears says how much is left, and once worn shows a ring
    /// of it, shorter and redder as it wears.
    #[test]
    fn a_tools_slot_shows_its_durability() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let theme = UiTheme::default();
        let pickaxe = fixture().default_item("fixture:pickaxe").unwrap();
        let slot = app
            .world_mut()
            .spawn(item_slot(&theme, ItemSlot::item(pickaxe)))
            .id();
        let shown = |app: &App| ring_of(app, slot, SlotRing::Wear);
        let tooltip = |app: &App| app.world().get::<Tooltip>(slot).unwrap().0.clone();
        let set = |app: &mut App, left: u32| {
            app.world_mut()
                .get_mut::<ItemSlot>(slot)
                .unwrap()
                .durability = Some(Durability {
                left: left * defaria_core::durability::WEAR_PER_USE,
                most: 200 * defaria_core::durability::WEAR_PER_USE,
            });
            app.update();
        };
        // New: said, but no ring.
        set(&mut app, 200);
        assert_eq!(shown(&app), None);
        assert!(
            tooltip(&app).ends_with("\nDurability: 200 of 200"),
            "{}",
            tooltip(&app)
        );
        set(&mut app, 150);
        let (_, left, healthy) = shown(&app).unwrap();
        assert_eq!(left, 0.75);
        set(&mut app, 10);
        let (_, left, worn) = shown(&app).unwrap();
        assert!((left - 0.05).abs() < 1e-6, "{left}");
        // Greener when healthy, redder when worn.
        let (healthy, worn) = (healthy.to_srgba(), worn.to_srgba());
        assert!(healthy.green > worn.green && worn.red > healthy.red);
        assert!(tooltip(&app).ends_with("\nDurability: 10 of 200"));
        // Broken: all round, and said.
        set(&mut app, 0);
        assert_eq!(shown(&app).map(|(_, filled, _)| filled), Some(1.0));
        assert!(tooltip(&app).ends_with("\nBroken: mend it to use it again"));
        // Not a tool any more: no ring, no line.
        app.world_mut()
            .get_mut::<ItemSlot>(slot)
            .unwrap()
            .durability = None;
        app.update();
        assert_eq!(shown(&app), None);
        assert!(!tooltip(&app).contains("Durability"));
    }

    /// An item with a bar shows its number of the copy's data in a ring
    /// and in the tooltip, inside a worn tool's.
    #[test]
    fn a_slot_shows_its_items_number() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .add_plugins(SlotPlugin);
        let lamp = fixture().default_item("fixture:hand_lamp").unwrap();
        let mut stack = ItemStack::new(lamp, 1);
        assert_eq!(slot_number(fixture(), &stack), Some(40.0), "as it starts");
        let table = [("charge".to_owned(), Value::Float(62.5))].into();
        stack.data.set_table(fixture(), lamp, table);
        assert_eq!(slot_number(fixture(), &stack), Some(62.5));
        // Not a number any more: a script's own doing.
        for other in [Value::Bool(true), Value::Float(f64::NAN)] {
            let table = [("charge".to_owned(), other)].into();
            stack.data.set_table(fixture(), lamp, table);
            assert_eq!(slot_number(fixture(), &stack), None);
        }

        let theme = UiTheme::default();
        let slot = app
            .world_mut()
            .spawn(item_slot(&theme, ItemSlot::item(lamp)))
            .id();
        let mut show = |number, durability| {
            *app.world_mut().get_mut::<ItemSlot>(slot).unwrap() = ItemSlot {
                number,
                durability,
                ..ItemSlot::item(lamp)
            };
            app.update();
            (
                ring_of(&app, slot, SlotRing::Number).map(|(at, filled, _)| (at, filled)),
                app.world().get::<Tooltip>(slot).unwrap().0.clone(),
            )
        };
        assert_eq!(show(None, None).0, None);
        let (ring, tooltip) = show(Some(62.5), None);
        assert_eq!(ring, Some((0.0, 0.625)));
        assert!(tooltip.ends_with("\nCharge: 62.5 of 100"), "{tooltip}");
        // More than it's full at fills it.
        assert_eq!(show(Some(250.0), None).0, Some((0.0, 1.0)));
        assert_eq!(show(Some(-3.0), None).0, Some((0.0, 0.0)));
        let worn = Durability { left: 1, most: 2 };
        assert_eq!(show(Some(10.0), Some(worn)).0, Some((theme.ring, 0.1)));
        assert_eq!(show(None, Some(worn)).0, None);
    }
}
