//! A recipe machine's progress ([`RecipeProgress`]), the block entity
//! part that keeps which recipe is running and how far it's got, saved
//! with the chunk and shown on the machine's screen. Running recipes is
//! the server's (`defaria_server::recipe`).

use std::{collections::BTreeMap, sync::Arc};

use bevy::prelude::*;

use crate::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Content, MachineRecipes, share},
};

/// A recipe machine's progress: the recipe it's running, whose inputs it
/// has taken, and how many of its ticks have run. Saved with the block
/// entity (but not [`RecipeProgress::status`]).
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct RecipeProgress {
    /// The running recipe's id ([`Recipe::id`]).
    pub recipe: Option<String>,
    /// Network ticks of it that have run.
    pub ticks: u32,
    /// Network ticks it takes in all; 0 while none is running.
    pub total: u32,
    pub status: RecipeStatus,
    /// Waiting for energy to start a recipe ([`RecipeStatus::NoEnergy`]
    /// with none running): what the first recipe it could start takes on
    /// its first tick, which it asks the network for. Not saved.
    pub start_cost: u64,
    /// The recipe it was running, and how far it had got, if no loaded mod
    /// defines it (or it isn't this machine's any more): kept, as the
    /// machine has taken its inputs, and gone on with once one does
    /// ([`Self::resume`]). It runs others until then.
    #[serde(skip)]
    pub missing: Option<(String, u32)>,
    /// What the machine runs and where, from its block: shared, so
    /// copying the progress each tick is cheap.
    /// Not sent to clients: what they show needs none of it.
    #[reflect(ignore)]
    #[serde(skip)]
    pub spec: Arc<MachineRecipes>,
}

/// What a recipe machine is doing.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
pub enum RecipeStatus {
    /// Nothing to do: no recipe's inputs are there.
    #[default]
    Idle,
    /// Running a recipe.
    Running,
    /// Waiting for energy: its buffer can't pay for the next tick.
    NoEnergy,
    /// Waiting for room: the outputs (or a generator's energy) don't fit.
    OutputFull,
    /// Waiting for fuel hot enough for the next tick.
    NeedsHeat(u32),
}

impl RecipeProgress {
    /// None running yet, for a machine that runs `spec`.
    pub fn of(spec: &Arc<MachineRecipes>) -> Self {
        Self {
            spec: spec.clone(),
            ..default()
        }
    }

    /// None running again, for one that's finished what it ran.
    pub fn clear(&mut self) {
        *self = Self {
            missing: self.missing.take(),
            ..Self::of(&self.spec)
        };
    }

    /// Runs `recipe` from `ticks` on, if it's a recipe of this machine's.
    fn run(&mut self, recipe: &str, ticks: u32, content: &Content) -> bool {
        let Some(found) = (content.recipe(recipe)).filter(|r| r.runs_on(&self.spec.tags)) else {
            return false;
        };
        self.recipe = Some(recipe.to_owned());
        self.total = self.spec.ticks(found);
        self.ticks = ticks.min(self.total);
        self.status = RecipeStatus::Running;
        self.start_cost = 0;
        true
    }

    /// Goes on with the recipe that was [`missing`](Self::missing), if
    /// there is one and a loaded mod defines it again.
    pub fn resume(&mut self, content: &Content) -> bool {
        let Some((recipe, ticks)) = self.missing.take() else {
            return false;
        };
        let runs = self.run(&recipe, ticks, content);
        if !runs {
            self.missing = Some((recipe, ticks));
        }
        runs
    }

    /// The energy it asks the network for to do the next `ticks` ticks'
    /// work, before its buffer is topped up: the running recipe's shares,
    /// or, waiting for energy to start one, that recipe's first tick.
    pub fn energy_need(&self, content: &Content, ticks: u32) -> u64 {
        let running = self.recipe.as_ref().and_then(|id| content.recipe(id));
        match running {
            Some(recipe) => {
                let (uses, total) = (self.spec.uses(recipe), self.spec.ticks(recipe));
                (self.ticks..total.min(self.ticks.saturating_add(ticks)))
                    .map(|tick| share(uses, tick, total))
                    .sum()
            }
            None if ticks > 0
                && matches!(
                    self.status,
                    RecipeStatus::NoEnergy | RecipeStatus::NeedsHeat(_)
                ) =>
            {
                self.start_cost
            }
            _ => 0,
        }
    }

    /// How far the running recipe has got, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.ticks as f32 / self.total as f32
        }
    }
}

impl BlockEntityPart for RecipeProgress {
    const KEY: &'static str = "recipe";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let spec = content.machine(state)?.recipes.clone()?;
        Some(Self::of(&Arc::new(spec)))
    }

    /// `{ recipe, ticks }` while one is running, `{}` otherwise, and
    /// `missing: { recipe, ticks }` with one no loaded mod defines.
    fn save(&self, _: &Content) -> Value {
        let run = |recipe: &str, ticks: u32| {
            BTreeMap::from([
                ("recipe".to_string(), Value::Text(recipe.to_owned())),
                ("ticks".to_string(), Value::Int(ticks.into())),
            ])
        };
        let mut table = (self.recipe.as_ref())
            .map(|recipe| run(recipe, self.ticks))
            .unwrap_or_default();
        if let Some((recipe, ticks)) = &self.missing {
            table.insert("missing".to_string(), Value::Table(run(recipe, *ticks)));
        }
        Value::Table(table)
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != 1 {
            return None;
        }
        let mut progress = Self::new(state, content)?;
        let table = value.as_table()?;
        let saved = |table: &BTreeMap<String, Value>| {
            let Some(Value::Text(id)) = table.get("recipe") else {
                return Some(None);
            };
            let ticks = u32::try_from(table.get("ticks")?.as_int()?).ok()?;
            Some(Some((id.clone(), ticks)))
        };
        if let Some(missing) = table.get("missing") {
            progress.missing = saved(missing.as_table()?)?;
        }
        let gone = saved(table)?.filter(|(recipe, ticks)| !progress.run(recipe, *ticks, content));
        // The one kept goes first, which leaves room to keep the other.
        if progress.recipe.is_none() {
            progress.resume(content);
        }
        if let Some((id, ticks)) = gone {
            // With another kept still, that one stays: only one can be.
            if progress.missing.is_none() {
                warn!("a machine was running `{id}`, which no mod that loaded has; it's kept");
                progress.missing = Some((id, ticks));
            } else {
                warn!("a machine was running `{id}`, which no mod that loaded has; it's lost");
            }
        }
        Some(progress)
    }
}
