//! Network kinds, and the conduits that make networks of them.

use bevy::prelude::*;

use super::{Def, fill::fill, material::hex_color, mix::Mix};
use crate::content::{
    Conduit, Content, NetworkKind, Property, Spans, qualify,
    schema::{Attribute, ConduitDef, NetworkDef, Solver, SpansDef},
};

/// The furthest a cable may reach, in blocks.
const MAX_REACH: u32 = 64;
/// The most cables one conduit may hold.
const MAX_SPANS: u32 = 16;

/// Adds the network kinds, in load order. What's wrong with any, by its file.
pub(super) fn add_networks(
    defs: &[Def<NetworkDef>],
    content: &mut Content,
) -> Vec<(String, String)> {
    let mut errors = Vec::new();
    for def in defs {
        let color = def
            .def
            .color
            .as_ref()
            .map(|color| hex_color("color", color));
        let color = color.transpose().unwrap_or_else(|error| {
            errors.push((def.file.clone(), error));
            None
        });
        content
            .network_index
            .insert(def.id.clone(), content.networks.len());
        content.networks.push(NetworkKind {
            id: def.id.clone(),
            name: def.def.name.clone(),
            solver: def.def.solver,
            color,
        });
    }
    errors
}

/// A conduit's `spans`, checked.
fn spans(def: &SpansDef) -> Result<Spans, String> {
    if !(2..=MAX_REACH).contains(&def.reach) {
        return Err(format!(
            "`reach` is {}; give it 2 to {MAX_REACH}",
            def.reach
        ));
    }
    if !(1..=MAX_SPANS).contains(&def.most) {
        return Err(format!("`most` is {}; give it 1 to {MAX_SPANS}", def.most));
    }
    if !def.at.iter().all(|at| (0.0..=1.0).contains(at)) {
        return Err("`at` is outside its block; give each 0 to 1".into());
    }
    if !(def.thickness > 0.0 && def.thickness <= 0.5) {
        return Err(format!(
            "`thickness` is {}; give it over 0 and up to 0.5",
            def.thickness
        ));
    }
    if !(0.0..=0.5).contains(&def.sag) {
        return Err(format!("`sag` is {}; give it 0 to 0.5", def.sag));
    }
    Ok(Spans {
        reach: def.reach,
        // Each state's own, once its textures bake.
        texture: 0,
        most: def.most,
        at: Vec3::from_array(def.at),
        thickness: def.thickness,
        sag: def.sag,
    })
}

/// A block's `conduit`, checked against its properties, to work out per
/// state.
pub(super) struct ConduitMix {
    network: usize,
    group: Option<String>,
    capacity: Mix,
    throughput: Mix,
    max_temperature: Option<Mix>,
    spans: Option<Spans>,
}

impl ConduitMix {
    pub(super) fn new(
        def: &ConduitDef,
        namespace: &str,
        properties: &[Property],
        content: &Content,
    ) -> Result<Self, String> {
        let id = qualify(&def.network, namespace).map_err(|error| format!("conduit: {error}"))?;
        let network = content
            .network(&id)
            .ok_or_else(|| format!("conduit: no network kind `{id}`"))?;
        let mix = |field: &str, def: &Attribute| {
            Mix::new(
                &format!("conduit.{field}"),
                field,
                def,
                properties,
                None,
                content,
            )
        };
        if def.spans.is_some() && content.networks[network].solver != Solver::Energy {
            return Err(format!(
                "conduit: `spans` is for networks whose solver is `energy`, and `{id}`'s isn't"
            ));
        }
        let spans = (def.spans.as_ref())
            .map(spans)
            .transpose()
            .map_err(|error| format!("conduit `spans`: {error}"))?;
        Ok(ConduitMix {
            network,
            spans,
            group: def.group.clone(),
            capacity: mix("capacity", &def.capacity)?,
            throughput: mix("throughput", &def.throughput)?,
            max_temperature: (def.max_temperature.as_ref())
                .map(|def| mix("max_temperature", def))
                .transpose()?,
        })
    }

    /// The conduit of the state with these values.
    pub(super) fn value(
        &self,
        properties: &[Property],
        index: &[usize],
        values: &[(String, String)],
        content: &Content,
    ) -> Result<Conduit, String> {
        let group = self
            .group
            .as_deref()
            .map(|group| fill(group, values))
            .transpose()
            .map_err(|error| format!("conduit group: {error}"))?;
        if group.as_deref() == Some("") {
            return Err("conduit group is empty".into());
        }
        Ok(Conduit {
            network: self.network,
            group,
            capacity: self.capacity.value(properties, index, content),
            throughput: self.throughput.value(properties, index, content),
            max_temperature: (self.max_temperature.as_ref())
                .map(|mix| mix.value(properties, index, content)),
            spans: self.spans,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::content::test_mod;

    /// What's wrong with a conduit's `spans`, or a network's `color`, is
    /// said of its file.
    #[test]
    fn mistakes_in_spans_and_colors_are_reported() {
        let errors = |solver: &str, color: &str, spans: &str| {
            let network = format!(r#"{{ name: "Net", solver: "{solver}", color: "{color}" }}"#);
            let pole = format!(
                r#"{{ model: "quad", textures: {{ all: "a" }},
                     properties: {{ connect: {{ connections: true }} }},
                     conduit: {{ network: "net", capacity: 1, throughput: 1, spans: {{ texture: "a", {spans} }} }} }}"#
            );
            test_mod(&[
                ("networks/net.json5", &network),
                ("blocks/pole.json5", &pole),
            ])
            .errors
        };
        let good = "#ffd23f";
        assert_eq!(errors("energy", good, "reach: 8"), [""; 0]);
        for (solver, color, spans, file, error) in [
            ("item", good, "reach: 8", "pole", "solver is `energy`"),
            ("energy", good, "reach: 1", "pole", "`reach` is 1"),
            ("energy", good, "reach: 65", "pole", "`reach` is 65"),
            ("energy", good, "reach: 8, most: 0", "pole", "`most` is 0"),
            ("energy", good, "reach: 8, most: 17", "pole", "`most` is 17"),
            ("energy", good, "reach: 8, at: [0, 2, 0]", "pole", "`at` is"),
            (
                "energy",
                good,
                "reach: 8, thickness: 0",
                "pole",
                "`thickness`",
            ),
            ("energy", good, "reach: 8, sag: 0.6", "pole", "`sag` is 0.6"),
            ("energy", "yellow", "reach: 8", "net", "color"),
        ] {
            let errors = errors(solver, color, spans);
            let said = |e: &String| e.contains(&format!("{file}.json5")) && e.contains(error);
            assert!(errors.iter().any(said), "{error}: {errors:?}");
        }
    }
}
