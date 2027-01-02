//! Each player's crafting queue: the hand recipes they asked for, made one
//! after another, a network tick at a time (see `defaria_core::crafting`
//! for how a request is planned).
//!
//! - A request ([`ClientMessage::Craft`]) from a player in survival is planned from what the player
//!   carries and becomes a [`CraftJob`] at the end of the queue, taking
//!   everything it needs from the player at once, so nothing they do
//!   meanwhile can leave it short. A request nothing can be made of is
//!   dropped.
//! - The first job's first step runs for its recipe's time. When it's
//!   done, an intermediate step's items go to the job, for the steps after
//!   it, and the recipe asked for's go to the player: or, if they don't
//!   fit (the weight limit), it waits until they do. Once a job's last
//!   step is done, whatever its intermediate steps made that nothing used
//!   goes to the player too (that last step waits for room for both).
//! - Switching to creative cancels the queue, giving back what it took:
//!   creative has no crafting.
//! - Cancelling ([`ClientMessage::CancelCraft`]) drops a job's last
//!   recipe asked for, or the whole job, and gives back what they took.
//! - What's queued isn't saved: a player saved with a queue is saved as if
//!   they'd cancelled it, with everything it took back.
//! - The client is sent a [`CraftView`] of the queue when it changes.

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::{
    block_edit::DropRng,
    network::{NetworkTick, on_network_tick},
    server::{Connection, ReceiveSystems},
};
use defaria_core::{
    content::{Content, HAND, ItemState},
    crafting::{
        CraftStep, CraftView, Items, MAX_KEEP, MAX_REQUEST, add, craftable_items, plan_known,
        repairs_left, shown_item,
    },
    durability,
    game_mode::{GameMode, GameModeSystems},
    inventory::{Inventory, ItemStack},
    net::{ClientMessage, ServerMessage},
    player::Player,
    recipe_knowledge::{Known, KnownRecipes},
};

/// The most jobs a queue holds; requests past it are dropped.
pub const MAX_JOBS: usize = 64;
/// The most steps a queue's jobs hold together; a request that would take
/// it past this is dropped.
pub const MAX_STEPS: usize = 10_000;

pub struct CraftingPlugin;

impl Plugin for CraftingPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<CraftingQueue>()
            .init_resource::<DropRng>()
            .register_required_components::<Player, CraftingQueue>()
            .add_message::<Crafted>()
            .add_systems(PreUpdate, take_requests.after(ReceiveSystems))
            .add_systems(Update, cancel_in_creative.after(GameModeSystems))
            .add_systems(
                FixedUpdate,
                run_crafting
                    .in_set(NetworkTick::Machines)
                    .run_if(on_network_tick),
            )
            .add_systems(Last, send_crafting);
    }
}

/// A player made something by hand: the outputs of a recipe they asked
/// for, as they're given (not those made on the way to it).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crafted {
    pub player: Entity,
    pub item: ItemState,
    pub count: u32,
}

/// A player's crafting queue: the jobs they asked for, first first.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct CraftingQueue {
    pub jobs: Vec<CraftJob>,
    /// The next job's number.
    next_id: u32,
    /// What the client was last sent of it.
    sent: Option<Vec<CraftView>>,
}

/// One request: a hand recipe asked for some number of times, with what
/// has to be made first.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct CraftJob {
    pub id: u32,
    /// What it's for: the recipe's first item.
    pub item: ItemState,
    /// The steps still to run, the one running first.
    pub steps: VecDeque<CraftStep>,
    /// What its intermediate steps made that later ones haven't used yet.
    pub made: Items,
    /// Network ticks of the first step that have run.
    pub ticks: u32,
    /// Extra capacity needed if the first step is waiting for room.
    pub weight_to_free: Option<f32>,
    /// Whether it's a repair, mending `item` rather than making it.
    pub repair: bool,
}

impl CraftJob {
    /// What it would give back if it were cancelled now: what it took from
    /// the player for every step still to run, and what it holds.
    pub fn refund(&self) -> Items {
        let mut items = self.made.clone();
        for step in &self.steps {
            for &(item, count) in &step.from_player {
                add(&mut items, item, count);
            }
        }
        items
    }

    /// How many more times the recipe asked for is made.
    pub fn units_left(&self) -> u32 {
        self.steps.iter().filter(|step| step.last).count() as u32
    }

    fn view(&self, content: &Content) -> CraftView {
        // Every unit ends with the same requested recipe. Count all of its
        // outputs of the shown item, including possible extra copies.
        let units = self.units_left();
        let last = self.steps.back().expect("a queued job has steps");
        let recipe = content.recipe(&last.recipe).expect("a planned recipe");
        let mut count = 0;
        let mut max_count = 0;
        for output in recipe
            .item_outputs()
            .filter(|output| output.item == self.item)
        {
            count += output.sure() * units;
            max_count += output.max * units;
        }
        let step = self.steps.front().expect("a queued job has steps");
        CraftView {
            id: self.id,
            item: self.item,
            count,
            max_count,
            making: if step.last {
                self.item
            } else {
                // Only a guaranteed output can be an ingredient.
                step.outputs[0].0
            },
            ticks: self.ticks,
            total: step.ticks,
            ticks_left: self
                .steps
                .iter()
                .map(|step| step.ticks)
                .sum::<u32>()
                .saturating_sub(self.ticks),
            weight_to_free: self.weight_to_free,
            repair: self.repair,
        }
    }
}

impl CraftingQueue {
    /// What cancelling every job would give back.
    pub fn refund(&self) -> Items {
        let mut items = Items::new();
        for job in &self.jobs {
            for (item, count) in job.refund() {
                add(&mut items, item, count);
            }
        }
        items
    }

    /// The queue as the client shows it.
    pub fn views(&self, content: &Content) -> Vec<CraftView> {
        self.jobs.iter().map(|job| job.view(content)).collect()
    }

    fn steps(&self) -> usize {
        self.jobs.iter().map(|job| job.steps.len()).sum()
    }

    /// Plans `recipe` up to `count` times from what `inventory` holds and
    /// queues it, taking what it needs. Returns how many times it'll be
    /// made: 0 if it can't be, or the queue is full.
    pub fn request(
        &mut self,
        content: &Content,
        inventory: &mut Inventory,
        recipe: &str,
        count: u32,
    ) -> u32 {
        self.request_known(content, inventory, recipe, count, Known::All, &[])
    }

    /// [`CraftingQueue::request`], with only the recipes `known` allows: a
    /// survival player's, those they know (`recipe_knowledge`). It leaves
    /// what's in `keep` alone.
    pub fn request_known(
        &mut self,
        content: &Content,
        inventory: &mut Inventory,
        recipe: &str,
        count: u32,
        known: Known,
        keep: &[ItemState],
    ) -> u32 {
        // Nobody picks out this many: it isn't the game asking.
        if keep.len() > MAX_KEEP {
            return 0;
        }
        let Some(recipe) = content.recipe(recipe).filter(|r| r.has_tag(HAND)) else {
            return 0;
        };
        // What a job's listed as: its first item, or what it mends.
        let Some(item) = shown_item(content, inventory, recipe) else {
            return 0;
        };
        // A repair, once for each worn tool it can mend.
        let count = count
            .clamp(1, MAX_REQUEST)
            .min(repairs_left(content, inventory, recipe));
        if self.jobs.len() >= MAX_JOBS || count == 0 {
            return 0;
        }
        let mut have = craftable_items(inventory);
        have.retain(|item, _| !keep.contains(item));
        let plan = plan_known(content, &have, recipe, count, known);
        if plan.units == 0 || self.steps() + plan.steps.len() > MAX_STEPS {
            return 0;
        }
        for (item, count) in plan.taken() {
            let taken = inventory.remove_kind(&ItemStack::new(item, 0), count);
            debug_assert!(taken, "the plan takes only what's there");
        }
        self.jobs.push(CraftJob {
            id: self.next_id,
            item,
            steps: plan.steps.into(),
            made: Items::new(),
            ticks: 0,
            weight_to_free: None,
            repair: recipe.repair.is_some(),
        });
        self.next_id = self.next_id.wrapping_add(1);
        plan.units
    }

    /// Cancels job `id`'s last recipe asked for, or with `all` the whole
    /// job, and gives back what that took. Returns whether there was such
    /// a job.
    pub fn cancel(
        &mut self,
        content: &Content,
        inventory: &mut Inventory,
        id: u32,
        all: bool,
    ) -> bool {
        let Some(index) = self.jobs.iter().position(|job| job.id == id) else {
            return false;
        };
        let job = &mut self.jobs[index];
        let last_unit = job.steps.back().map_or(0, |step| step.unit);
        let running = job.steps.front().map_or(0, |step| step.unit);
        if all || running == last_unit {
            let job = self.jobs.remove(index);
            give_back(content, inventory, &job.refund());
            return true;
        }
        let mut refund = Items::new();
        while job.steps.back().is_some_and(|step| step.unit == last_unit) {
            let step = job.steps.pop_back().expect("checked");
            for (item, count) in step.from_player {
                add(&mut refund, item, count);
            }
        }
        give_back(content, inventory, &refund);
        true
    }

    /// Runs the first job for a network tick, adding to `made` the
    /// outputs of the recipe asked for it gives. Returns whether it
    /// changed the inventory.
    pub fn tick(
        &mut self,
        content: &Content,
        inventory: &mut Inventory,
        made: &mut Items,
        rng: &mut u64,
    ) -> bool {
        let Some(job) = self.jobs.first_mut() else {
            return false;
        };
        // A job goes as its last step finishes, or is cancelled whole.
        let step = job.steps.front().expect("a queued job has steps");
        if job.ticks < step.ticks {
            job.ticks += 1;
        }
        if job.ticks < step.ticks {
            return false;
        }
        let recipe = content.recipe(&step.recipe).expect("a planned recipe");
        if step.last {
            // Waiting for room mustn't reveal the roll while cancellation
            // still refunds this step. Allow for every possible output.
            let mut weight: f32 = recipe
                .item_outputs()
                .map(|output| ItemStack::new(output.item, output.max).weight(content))
                .sum();
            // The final step also returns what's left of earlier steps.
            if job.steps.len() == 1 {
                let mut left = job.made.clone();
                take(&mut left, &step.from_job);
                weight += weight_of(content, &left) + weight_of(content, &step.kept);
            }
            job.weight_to_free = inventory.weight_to_free(content, weight);
            if job.weight_to_free.is_some() {
                return false;
            }
        }
        let outputs = recipe.roll_outputs(rng);
        job.ticks = 0;
        let step = job.steps.pop_front().expect("checked");
        take(&mut job.made, &step.from_job);
        for &(item, count) in &step.kept {
            add(&mut job.made, item, count);
        }
        let mut changed = false;
        if step.last {
            give_back(content, inventory, &outputs);
            made.extend_from_slice(&outputs);
            changed = true;
            // A repair mends the most worn tool it can, or, with none left
            // worn (mended by an earlier job, or thrown away), gives back
            // what it took.
            if let Some(repair) = &recipe.repair
                && durability::repair(content, inventory, &repair.items, repair.share).is_none()
            {
                give_back(content, inventory, &step.from_player);
                give_back(content, inventory, &step.from_job);
            }
        } else {
            for &(item, count) in &outputs {
                add(&mut job.made, item, count);
            }
        }
        if job.steps.is_empty() {
            let job = self.jobs.remove(0);
            changed |= !job.made.is_empty();
            give_back(content, inventory, &job.made);
        }
        changed
    }
}

/// Takes `taken` out of `items`.
fn take(items: &mut Items, taken: &Items) {
    for &(item, count) in taken {
        if let Some((_, held)) = items.iter_mut().find(|(there, _)| *there == item) {
            *held = held.saturating_sub(count);
        }
    }
    items.retain(|&(_, count)| count > 0);
}

/// What `items` weigh together.
fn weight_of(content: &Content, items: &Items) -> f32 {
    items
        .iter()
        .map(|&(item, count)| ItemStack::new(item, count).weight(content))
        .sum()
}

/// Puts `items` in `inventory`, whatever its weight limit: they were the
/// player's, or are what they asked for and were checked to fit.
pub fn give_back(content: &Content, inventory: &mut Inventory, items: &Items) {
    let limit = inventory.max_weight.take();
    for &(item, count) in items {
        if count > 0 {
            inventory.add(content, ItemStack::new(item, count));
        }
    }
    inventory.max_weight = limit;
}

/// Queues and cancels what players ask for.
fn take_requests(
    content: Res<Content>,
    mut players: Query<(
        &Connection,
        &mut Inventory,
        &mut CraftingQueue,
        Option<&GameMode>,
        &KnownRecipes,
    )>,
) {
    for (connection, mut inventory, mut queue, mode, known) in &mut players {
        // Creative has no crafting.
        let creative = mode.is_none_or(|mode| mode.is_creative());
        // Only what they know.
        let known = Known::Only(&known.0);
        for message in connection.inbox() {
            match message {
                ClientMessage::Craft {
                    recipe,
                    count,
                    keep,
                } if !creative => {
                    queue.request_known(&content, &mut inventory, recipe, *count, known, keep);
                }
                ClientMessage::CancelCraft { job, all } => {
                    queue.cancel(&content, &mut inventory, *job, *all);
                }
                _ => {}
            }
        }
    }
}

/// Runs each player's queue for a network tick.
fn run_crafting(
    content: Res<Content>,
    mut rng: ResMut<DropRng>,
    mut players: Query<(Entity, &mut Inventory, &mut CraftingQueue)>,
    mut crafted: MessageWriter<Crafted>,
) {
    let mut made = Items::new();
    for (player, mut inventory, mut queue) in &mut players {
        if queue.jobs.is_empty() {
            continue;
        }
        // Only marked changed when it is, so the player's state isn't
        // sent again every tick.
        if queue.tick(
            &content,
            inventory.bypass_change_detection(),
            &mut made,
            &mut rng.0,
        ) {
            inventory.set_changed();
        }
        for (item, count) in made.drain(..) {
            crafted.write(Crafted {
                player,
                item,
                count,
            });
        }
    }
}

/// Cancels the queue of a player who switches to creative, which has no
/// crafting (nor a screen to see the queue on), giving back what it took.
fn cancel_in_creative(
    content: Res<Content>,
    mut players: Query<(&GameMode, &mut Inventory, &mut CraftingQueue), Changed<GameMode>>,
) {
    for (mode, mut inventory, mut queue) in &mut players {
        if mode.is_creative() && !queue.jobs.is_empty() {
            give_back(&content, &mut inventory, &queue.refund());
            queue.jobs.clear();
        }
    }
}

/// Sends each client its queue when it changes.
fn send_crafting(content: Res<Content>, mut players: Query<(&mut Connection, &mut CraftingQueue)>) {
    for (mut connection, mut queue) in &mut players {
        if !queue.is_changed() && queue.sent.is_some() {
            continue;
        }
        let views = queue.views(&content);
        if queue.sent.as_ref() != Some(&views) {
            connection.send(ServerMessage::Crafting(views.clone()));
            queue.bypass_change_detection().sent = Some(views);
        }
    }
}

#[cfg(test)]
mod tests;
