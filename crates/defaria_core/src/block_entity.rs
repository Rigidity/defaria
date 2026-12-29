//! What block entities are made of, as both sides know them: a part's
//! saved form ([`Value`], [`SavedPart`]), a block entity as a chunk keeps
//! it while it isn't spawned ([`BlockEntityData`]), and the trait parts
//! implement ([`BlockEntityPart`]), which the machine parts the client is
//! sent do too. Spawning, indexing and saving block entities is the
//! server's (`defaria_server::block_entity`), which the module docs there
//! describe.

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::content::{BlockState, Content};

mod value;

pub use value::{MAX_DEPTH, MAX_SAVED_DEPTH, Value};

/// The key of the part that's a block's own `data`, which scripts keep.
pub const DATA_KEY: &str = "data";

/// A block entity as it's kept in a chunk that isn't spawned, and saved.
#[derive(Reflect, Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockEntityData {
    /// The id of the block that has it. On loading, one whose voxel isn't
    /// that block any more is dropped.
    pub kind: String,
    /// Each part's saved value, by its [`BlockEntityPart::KEY`].
    pub parts: BTreeMap<String, SavedPart>,
}

/// A part of a block entity, saved.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedPart {
    /// The [`BlockEntityPart::VERSION`] that saved it.
    pub version: u32,
    pub value: Value,
}

/// What becomes of a part when its block is broken into an item that places
/// it again (`inventory::packed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taking {
    /// It's left behind: spilled, or gone.
    Left,
    /// It goes with the item if another part does, but isn't worth keeping
    /// the item apart from new ones for.
    Along,
    /// It goes with the item.
    Taken,
}

/// A component a feature adds to block entities, saved with them.
pub trait BlockEntityPart: Component + Sized {
    /// What it's saved under, unique among parts.
    const KEY: &'static str;
    /// Its saved form's version, passed back to [`BlockEntityPart::load`].
    /// Bump it when the form changes.
    const VERSION: u32 = 1;
    /// Whether it's saved. A part that's worked out from the voxel's state
    /// (a machine's ports) isn't: it's made with [`BlockEntityPart::new`]
    /// every time its block entity is, and never written to the save.
    const SAVED: bool = true;

    /// What a new block entity in a voxel of `state` starts with: `None`
    /// if that block's block entities don't have this part.
    fn new(state: BlockState, content: &Content) -> Option<Self>;

    /// Its saved form. `content` names what needs naming (items, say),
    /// since indices into it aren't kept between runs.
    fn save(&self, content: &Content) -> Value;

    /// Does this loaded part retain all the saved data? An expanded
    /// storage part may have added empty slots without losing cargo.
    fn preserves(&self, value: &Value, content: &Content) -> bool {
        self.save(content) == *value
    }

    /// Reads back what [`BlockEntityPart::save`] saved, at `version`, for a
    /// voxel of `state`. `None` if it can't, and the block entity gets a
    /// new part instead.
    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self>;

    /// What becomes of it when its block, of `state`, is broken into its own
    /// item. One no different from a new one's is always left, so what
    /// holds nothing stacks. Anything saved is taken unless it says
    /// otherwise, since it would be lost.
    fn taking(&self) -> Taking {
        Taking::Taken
    }
}
