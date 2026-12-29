//! Recipes with `shapes`: what a recipe does to a block, done to each
//! [shape](crate::content::shaped_id) of it too, so one that dyes wool dyes
//! its slabs and stairs.

use super::{ItemState, Recipe, RecipeInput, RecipeOutput, check_shape_recipe};
use crate::{
    content::{Content, schema::BlockShapeDef, shaped_id},
    machine::SLOT_SIZE,
};

/// `recipes`, a file's, each done to the pieces of every one of `shapes`
/// (each with its id) that cuts blocks: those with a `recipe`, which says
/// how many pieces a block is. A shape its blocks don't come in is left
/// out. An error if every shape is.
pub(in crate::content) fn bake_shaped<'a>(
    recipes: &[Recipe],
    shapes: impl Iterator<Item = (&'a str, &'a BlockShapeDef)>,
    content: &Content,
) -> Result<Vec<Recipe>, String> {
    let mut made: Vec<Recipe> = Vec::new();
    for (id, def) in shapes {
        let Some(cut) = (def.recipe.as_ref()).filter(|cut| check_shape_recipe(cut).is_ok()) else {
            continue;
        };
        let shape = Shape {
            id,
            def,
            makes: cut.makes.unwrap_or(1),
            takes: cut.takes.unwrap_or(1),
            content,
        };
        for recipe in recipes {
            // Materials the shape leaves out can make two of them the same.
            let recipe = shape.recipe(recipe).filter(|new| {
                !(made.iter()).any(|old| old.inputs == new.inputs && old.outputs == new.outputs)
            });
            made.extend(recipe);
        }
    }
    if made.is_empty() {
        return Err(
            "`shapes`: it doesn't turn a block that shapes cut into another, so there are no \
             pieces for it to work on"
                .into(),
        );
    }
    Ok(made)
}

/// A shape that cuts `takes` of a block into `makes` pieces.
struct Shape<'a> {
    id: &'a str,
    def: &'a BlockShapeDef,
    makes: u32,
    takes: u32,
    content: &'a Content,
}

impl Shape<'_> {
    /// `recipe` with the blocks it takes and gives in this shape, and the
    /// rest as it is (what it keeps too). None if it takes or gives none
    /// that come in it.
    ///
    /// It takes as many pieces as its blocks are cut into, rounded down, and
    /// gives them back in the recipe's own proportion, so rounding never
    /// makes more of a block than there was.
    fn recipe(&self, recipe: &Recipe) -> Option<Recipe> {
        let mut inputs = recipe.inputs.clone();
        // The pieces of each input that has any, with how many blocks.
        let mut taken: Vec<(&mut u32, u32)> = Vec::new();
        for input in &mut inputs {
            let RecipeInput::Item {
                items,
                count,
                keep: false,
            } = input
            else {
                continue;
            };
            let mut pieces: Vec<ItemState> =
                items.iter().flat_map(|&item| self.pieces(item)).collect();
            if !pieces.is_empty() {
                pieces.sort();
                pieces.dedup();
                *items = pieces;
                let blocks = *count;
                taken.push((count, blocks));
            }
        }
        // Pieces per block: as cut, or fewer where that's more than a slot's
        // worth.
        let (mut per, mut of) = (self.makes, self.takes);
        let given = (recipe.outputs.iter()).filter_map(|output| match output {
            RecipeOutput::Item(output) => self.piece(output.item).map(|_| output.max),
            _ => None,
        });
        for blocks in taken.iter().map(|&(_, blocks)| blocks).chain(given) {
            if blocks * per > SLOT_SIZE * of {
                (per, of) = (SLOT_SIZE, blocks);
            }
        }
        // What's given is by the input that gives the fewest pieces a block.
        let (mut least, mut blocks) = (0, 0);
        for (count, input) in taken {
            *count = (input * per / of).max(1);
            if blocks == 0 || *count * blocks < least * input {
                (least, blocks) = (*count, input);
            }
        }
        if blocks == 0 {
            return None;
        }
        let mut outputs = recipe.outputs.clone();
        let mut gives = false;
        for output in &mut outputs {
            let RecipeOutput::Item(output) = output else {
                continue;
            };
            let Some(piece) = self.piece(output.item) else {
                continue;
            };
            // It only changes what the shape leaves out.
            let same = |input: &RecipeInput| matches!(input, RecipeInput::Item { items, .. } if *items == [piece]);
            if inputs.iter().any(same) {
                return None;
            }
            output.item = piece;
            output.min = output.min * least / blocks;
            output.max = output.max * least / blocks;
            // Too few blocks for even one piece.
            if output.max == 0 {
                return None;
            }
            gives = true;
        }
        let materials = &recipe.id[recipe.template().len()..];
        gives.then(|| Recipe {
            id: format!("{}({}){materials}", recipe.file, self.id),
            inputs,
            outputs,
            ..recipe.clone()
        })
    }

    /// The item states of this shape that `item`, a block's, is cut into: in
    /// its materials. None if it doesn't come in the shape, or has what the
    /// shape leaves out: a slab of ore-bearing stone would be plain stone's.
    fn pieces(&self, item: ItemState) -> Vec<ItemState> {
        let block = self
            .content
            .item_of(item)
            .zip(self.content.item_state(item));
        let Some((block, info)) = block else {
            return Vec::new();
        };
        let Some(pieces) = self.content.item(&shaped_id(self.id, &block.id)) else {
            return Vec::new();
        };
        let plain = self.content.item_state(block.default_state());
        let kept = |name: &String| {
            !self.def.properties.contains_key(name)
                && (pieces.properties.iter()).any(|property| property.name == *name)
        };
        let left_out = (info.values.iter())
            .filter(|(name, _)| !kept(name))
            .any(|value| plain.is_some_and(|plain| !plain.values.contains(value)));
        if left_out {
            return Vec::new();
        }
        (pieces.first_state..pieces.first_state + pieces.state_count)
            .map(ItemState)
            .filter(|&piece| {
                // The shape may have a property with the name of one it
                // leaves out of the block's, which isn't it.
                self.content.item_state(piece).is_some_and(|piece| {
                    (piece.values.iter())
                        .filter(|(name, _)| !self.def.properties.contains_key(name))
                        .all(|value| info.values.contains(value))
                })
            })
            .collect()
    }

    /// The one of [`Self::pieces`] a recipe gives: with the shape's own
    /// properties, if its item has any, at their defaults.
    fn piece(&self, item: ItemState) -> Option<ItemState> {
        let pieces = self.pieces(item);
        let first = *pieces.first()?;
        let default = self.content.item_of(first)?.default_state();
        let default = self.content.item_state(default)?;
        let own = |piece: &ItemState| {
            self.content.item_state(*piece).is_some_and(|piece| {
                (piece.values.iter())
                    .filter(|(name, _)| self.def.properties.contains_key(name))
                    .all(|value| default.values.contains(value))
            })
        };
        Some(pieces.iter().copied().find(own).unwrap_or(first))
    }
}

#[cfg(test)]
mod tests;
