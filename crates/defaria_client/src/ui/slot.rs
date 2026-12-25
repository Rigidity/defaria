//! The item slot widget: a framed square showing an item's icon and, for
//! more than one, how many in its corner. A fluid container's slot also
//! shows how full it is, in a gauge down its left edge in the fluid's
//! color, and says what it holds in its tooltip. A tool that wears says how
//! much is left in its tooltip, and once worn shows it in a bar along its
//! bottom, green to red. An item with a `bar` (`content::ItemBar`) shows the
//! number of its data it's for in one there too, above that, and in its
//! tooltip. The pointer can hover it (a
//! lighter frame, and the item's name as a tooltip) and click it. A
//! selected slot has a gold frame.
//!
//! Slots don't know what clicking them means: whoever spawns one observes
//! picking's events on it (such as `PointerPress`) and sets its
//! [`ItemSlot`].

use bevy::{picking::hover::Hovered, prelude::*};

use super::fluid::{fluid_color, fluid_name, format_fluid};
use super::{ItemIcon, Tooltip, UiTheme, UiWidgetSystems, icon::show_icons};
use defaria_core::{
    content::{BlockState, Content, ItemBar, ItemState},
    durability::Durability,
    fluid_container,
    inventory::{Inventory, ItemStack},
};

pub struct SlotPlugin;

impl Plugin for SlotPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ItemSlot>()
            .register_type::<OwnTooltip>()
            .add_systems(
                PostUpdate,
                (show_slot_items, show_slot_numbers, style_slots)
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
    /// For a fluid container, what it holds.
    pub fluid: Option<SlotFluid>,
    /// For a tool that wears, how much is left.
    pub durability: Option<Durability>,
    /// For an item with a `bar`, the number it shows.
    pub number: Option<f32>,
    /// For an item no loaded mod defines, its name as it was saved
    /// ([`ItemData::missing_name`]).
    pub missing: Option<String>,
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

    /// The gauge's color: the fluid's, a little lighter, so it stands out
    /// on the gauge's dark track in a small slot.
    fn color(self, content: &Content) -> Color {
        fluid_color(content, self.fluid).lighter(0.15)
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

/// The icon inside an [`ItemSlot`].
#[derive(Component, Debug, Clone, Copy)]
struct SlotIcon;

/// The count in an [`ItemSlot`]'s corner.
#[derive(Component, Debug, Clone, Copy)]
struct SlotCount;

/// The empty part of a fluid gauge: dark, so any fluid's color shows on
/// it, over the sky or the ground.
const GAUGE_TRACK: Color = Color::srgba(0.0, 0.0, 0.0, 0.6);

/// The durability bar along a worn tool's [`ItemSlot`]'s bottom.
#[derive(Component, Debug, Clone, Copy)]
struct SlotWear;

/// How much of a [`SlotWear`] is filled: what's left.
#[derive(Component, Debug, Clone, Copy)]
struct SlotWearFill;

/// A durability bar's color: green when new, through yellow, to red.
pub fn wear_color(durability: Durability) -> Color {
    let hue = durability.fraction().clamp(0.0, 1.0) * 120.0;
    Color::hsl(hue, 0.8, 0.45)
}

/// The tooltip's line for a tool that wears.
pub fn durability_text(durability: Durability) -> String {
    let (left, most) = durability.uses();
    format!("Durability: {left} of {most}")
}

/// The bar along an [`ItemSlot`]'s bottom for a number in its item's data,
/// above the [`SlotWear`] when that shows.
#[derive(Component, Debug, Clone, Copy)]
struct SlotNumber;

/// How much of a [`SlotNumber`] is filled.
#[derive(Component, Debug, Clone, Copy)]
struct SlotNumberFill;

/// The number of its data that `stack`'s item shows a bar of, if it has
/// one.
pub fn slot_number(content: &Content, stack: &ItemStack) -> Option<f32> {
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

/// The fluid gauge down an [`ItemSlot`]'s left edge, shown for a fluid
/// container.
#[derive(Component, Debug, Clone, Copy)]
struct SlotGauge;

/// How far up a [`SlotGauge`] is filled.
#[derive(Component, Debug, Clone, Copy)]
struct SlotGaugeFill;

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
    let (item, count) = (slot.item, slot.count);
    (
        slot,
        Node {
            width: px(theme.slot_size),
            height: px(theme.slot_size),
            border: UiRect::all(px(theme.slot_border)),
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
            (
                SlotCount,
                Text::new(count_text(count)),
                theme.text_font(),
                TextColor(theme.text),
                TextShadow {
                    offset: Vec2::splat(1.0),
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    right: px(2),
                    bottom: px(0),
                    ..default()
                },
                Pickable::IGNORE,
            ),
            (
                SlotGauge,
                Node {
                    display: Display::None,
                    position_type: PositionType::Absolute,
                    left: px(1),
                    top: px(4),
                    bottom: px(4),
                    width: px(4),
                    ..default()
                },
                BackgroundColor(GAUGE_TRACK),
                Pickable::IGNORE,
                children![(
                    SlotGaugeFill,
                    Node {
                        position_type: PositionType::Absolute,
                        left: px(0),
                        bottom: px(0),
                        width: percent(100),
                        height: percent(0),
                        ..default()
                    },
                    BackgroundColor(Color::NONE),
                    Pickable::IGNORE,
                )],
            ),
            slot_bar(SlotWear, SlotWearFill),
            slot_bar(SlotNumber, SlotNumberFill),
        ],
    )
}

/// A bar along a slot's bottom, hidden until there's something to show:
/// `track`, and the part of it that's filled, `fill`.
fn slot_bar(track: impl Component, fill: impl Component) -> impl Bundle {
    (
        track,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            left: px(4),
            right: px(4),
            bottom: px(2),
            height: px(3),
            ..default()
        },
        BackgroundColor(GAUGE_TRACK),
        Pickable::IGNORE,
        children![(
            fill,
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                bottom: px(0),
                width: percent(100),
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
        )],
    )
}

/// Passes each changed slot's item to its icon, count, gauge, durability
/// bar and tooltip.
fn show_slot_items(
    content: Res<Content>,
    mut slots: Query<(&ItemSlot, &Children, &mut Tooltip, Has<OwnTooltip>), Changed<ItemSlot>>,
    mut icons: Query<&mut ItemIcon, With<SlotIcon>>,
    mut counts: Query<&mut Text, With<SlotCount>>,
    mut gauges: Query<
        (&mut Node, &Children),
        (
            With<SlotGauge>,
            Without<SlotGaugeFill>,
            Without<SlotWear>,
            Without<SlotWearFill>,
        ),
    >,
    mut fills: Query<
        (&mut Node, &mut BackgroundColor),
        (
            With<SlotGaugeFill>,
            Without<SlotWear>,
            Without<SlotWearFill>,
        ),
    >,
    mut wears: Query<(&mut Node, &Children), (With<SlotWear>, Without<SlotWearFill>)>,
    mut wear_fills: Query<(&mut Node, &mut BackgroundColor), With<SlotWearFill>>,
) {
    for (slot, children, mut tooltip, own) in &mut slots {
        // Its name, property values and description.
        let mut text = match &slot.missing {
            Some(name) => missing_text(name),
            None => (slot.item)
                .and_then(|item| content.item_tooltip(item))
                .unwrap_or_default(),
        };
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
        let durability = slot.durability.filter(|_| slot.item.is_some());
        if let Some(durability) = durability {
            text = format!("{text}\n{}", durability_text(durability));
        }
        if let Some((bar, number)) = shown_number(&content, slot) {
            text = format!("{text}\n{}", bar_text(bar, number));
        }
        if !own && tooltip.0 != text {
            tooltip.0 = text;
        }
        for &child in children {
            if let Ok((mut node, gauge)) = gauges.get_mut(child) {
                let fluid = slot.fluid.filter(|_| slot.item.is_some());
                let display = if fluid.is_some() {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != display {
                    node.display = display;
                }
                for &fill in gauge {
                    if let (Some(fluid), Ok((mut node, mut color))) = (fluid, fills.get_mut(fill)) {
                        node.height = percent(fluid.fraction() * 100.0);
                        color.set_if_neq(BackgroundColor(fluid.color(&content)));
                    }
                }
            }
            if let Ok((mut node, bar)) = wears.get_mut(child) {
                // Only once it's worn, as a new tool needs no bar.
                let worn = durability.filter(|durability| durability.is_worn());
                let display = if worn.is_some() {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != display {
                    node.display = display;
                }
                for &fill in bar {
                    if let (Some(worn), Ok((mut node, mut color))) =
                        (worn, wear_fills.get_mut(fill))
                    {
                        node.width = percent(worn.fraction() * 100.0);
                        color.set_if_neq(BackgroundColor(wear_color(worn)));
                    }
                }
            }
            if let Ok(mut icon) = icons.get_mut(child) {
                icon.set_if_neq(ItemIcon(slot.item));
            }
            if let Ok(mut text) = counts.get_mut(child) {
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

/// Shows each changed slot's number, if its item has a bar for one.
fn show_slot_numbers(
    content: Res<Content>,
    slots: Query<(&ItemSlot, &Children), Changed<ItemSlot>>,
    mut bars: Query<(&mut Node, &Children), (With<SlotNumber>, Without<SlotNumberFill>)>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<SlotNumberFill>>,
) {
    for (slot, children) in &slots {
        let shown = shown_number(&content, slot);
        let worn = slot
            .durability
            .is_some_and(|durability| durability.is_worn());
        for &child in children {
            let Ok((mut node, bar)) = bars.get_mut(child) else {
                continue;
            };
            let display = if shown.is_some() {
                Display::Flex
            } else {
                Display::None
            };
            let bottom = px(if worn { 6 } else { 2 });
            if (node.display, node.bottom) != (display, bottom) {
                (node.display, node.bottom) = (display, bottom);
            }
            let Some((shown, number)) = shown else {
                continue;
            };
            for &fill in bar {
                if let Ok((mut node, mut color)) = fills.get_mut(fill) {
                    node.width = percent((number / shown.max).clamp(0.0, 1.0) * 100.0);
                    color.set_if_neq(BackgroundColor(shown.color));
                }
            }
        }
    }
}

/// The frame color (gold when selected, light while hovered), and the
/// icon: faded while dimmed, and invisible with no item.
fn style_slots(
    theme: Res<UiTheme>,
    mut slots: Query<(&ItemSlot, &Hovered, &mut BorderColor, &Children)>,
    mut icons: Query<&mut ImageNode, With<SlotIcon>>,
) {
    for (slot, hovered, mut border, children) in &mut slots {
        // No item: nothing at all. An image node without an image draws a
        // white box, so it has to be see-through.
        let tint = match (slot.item, slot.dimmed || slot.faded) {
            (None, _) => Color::NONE,
            (Some(_), true) => Color::WHITE.with_alpha(0.3),
            (Some(_), false) => Color::WHITE,
        };
        for &child in children {
            if let Ok(mut icon) = icons.get_mut(child)
                && icon.color != tint
            {
                icon.color = tint;
            }
        }
        let color = if slot.selected {
            theme.slot_selected
        } else if hovered.get() {
            theme.slot_hovered
        } else {
            theme.slot_edge
        };
        border.set_if_neq(BorderColor::all(color));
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
        assert_eq!(tint(&app), Color::WHITE.with_alpha(0.3));
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().dimmed = false;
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
        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().selected = false;
        app.update();
        assert_eq!(
            *app.world().get::<BorderColor>(slot).unwrap(),
            BorderColor::all(theme.slot_hovered)
        );
    }
}

#[cfg(test)]
mod gauge_tests {
    use super::super::icon::{IconPlugin, ItemIcons};
    use super::*;
    use defaria_core::{
        block_entity::Value,
        content::{block, fixture},
    };

    /// A fluid container's slot shows a gauge filled as far as it's full,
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
        let gauge = app.world().get::<Children>(slot).unwrap()[2];
        let fill = app.world().get::<Children>(gauge).unwrap()[0];
        let shown = |app: &App| app.world().get::<Node>(gauge).unwrap().display;
        assert_eq!(shown(&app), Display::None);
        assert_eq!(app.world().get::<Tooltip>(slot).unwrap().0, "Bucket");

        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().fluid = Some(SlotFluid {
            fluid: Some(block("water")),
            amount: 500,
            capacity: 1000,
        });
        app.update();
        assert_eq!(shown(&app), Display::Flex);
        assert_eq!(app.world().get::<Node>(fill).unwrap().height, percent(50));
        assert_eq!(
            app.world().get::<Tooltip>(slot).unwrap().0,
            "Bucket\nWater: 500 L of 1,000 L"
        );

        app.world_mut().get_mut::<ItemSlot>(slot).unwrap().fluid = None;
        app.update();
        assert_eq!(shown(&app), Display::None);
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

    /// A tool that wears says how much is left, and once worn shows a bar
    /// of it along its bottom, shorter and redder as it wears.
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
        let bar = app.world().get::<Children>(slot).unwrap()[3];
        let fill = app.world().get::<Children>(bar).unwrap()[0];
        let shown = |app: &App| app.world().get::<Node>(bar).unwrap().display;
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
        // New: said, but no bar.
        set(&mut app, 200);
        assert_eq!(shown(&app), Display::None);
        assert!(
            tooltip(&app).ends_with("\nDurability: 200 of 200"),
            "{}",
            tooltip(&app)
        );
        set(&mut app, 150);
        assert_eq!(shown(&app), Display::Flex);
        assert_eq!(app.world().get::<Node>(fill).unwrap().width, percent(75));
        let healthy = app.world().get::<BackgroundColor>(fill).unwrap().0;
        set(&mut app, 10);
        assert_eq!(app.world().get::<Node>(fill).unwrap().width, percent(5));
        let worn = app.world().get::<BackgroundColor>(fill).unwrap().0;
        // Greener when healthy, redder when worn.
        let (healthy, worn) = (healthy.to_srgba(), worn.to_srgba());
        assert!(healthy.green > worn.green && worn.red > healthy.red);
        assert!(tooltip(&app).ends_with("\nDurability: 10 of 200"));
        // Not a tool any more: no bar, no line.
        app.world_mut()
            .get_mut::<ItemSlot>(slot)
            .unwrap()
            .durability = None;
        app.update();
        assert_eq!(shown(&app), Display::None);
        assert!(!tooltip(&app).contains("Durability"));
    }

    /// An item with a bar shows its number of the copy's data in it and in
    /// the tooltip, clear of a worn tool's.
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
            let bar = app.world().get::<Children>(slot).unwrap()[4];
            let fill = app.world().get::<Children>(bar).unwrap()[0];
            let node = app.world().get::<Node>(bar).unwrap();
            (
                (node.display != Display::None).then_some(node.bottom),
                app.world().get::<Node>(fill).unwrap().width,
                app.world().get::<Tooltip>(slot).unwrap().0.clone(),
            )
        };
        assert_eq!(show(None, None).0, None);
        let (at, width, tooltip) = show(Some(62.5), None);
        assert_eq!((at, width), (Some(px(2)), percent(62.5)));
        assert!(tooltip.ends_with("\nCharge: 62.5 of 100"), "{tooltip}");
        // More than it's full at fills it.
        assert_eq!(show(Some(250.0), None).1, percent(100));
        assert_eq!(show(Some(-3.0), None).1, percent(0));
        let worn = Durability { left: 1, most: 2 };
        assert_eq!(show(Some(10.0), Some(worn)).0, Some(px(6)));
        assert_eq!(show(None, Some(worn)).0, None);
    }
}
