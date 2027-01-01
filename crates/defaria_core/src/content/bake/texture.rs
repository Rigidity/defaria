//! Texture files: their layers and inputs, and the tiles baked from them.

use std::collections::BTreeMap;

use bevy::platform::collections::HashMap;

use super::{Def, fill::fill, material::palette};
use crate::{
    content::palette::Palette,
    content::{
        Animation, BlockState, Connect, ConnectPieces, Content, Piece, Texture, TextureLayer,
        check_name, matcher, qualify,
        schema::{
            AnimationDef, LayerDef, LayerImagesDef, MatcherDef, MaterialDef, TextureDef, TextureRef,
        },
    },
};

/// A texture file, checked, with its inputs still to fill.
pub(super) struct Template {
    foliage: f32,
    layers: Vec<LayerTemplate>,
    animation: Option<Animation>,
    connect: Option<ConnectTemplate>,
    /// The inputs its layers use, and for a `#tag` input the tags its
    /// materials need one of.
    inputs: BTreeMap<String, Option<Vec<String>>>,
}

impl Template {
    /// Whether every input is a `#tag`, so the texture is baked for every
    /// combination of tagged materials at load.
    fn permutes(&self) -> bool {
        !self.inputs.is_empty() && self.inputs.values().all(Option::is_some)
    }
}

/// A texture's `connect`, checked: its pieces with their inputs still to
/// fill, and its `with` until the blocks are in.
struct ConnectTemplate {
    pieces: PiecesTemplate,
    with: Option<MatcherDef>,
}

enum PiecesTemplate {
    Layers(Vec<LayerTemplate>),
    Border(u32),
}

struct LayerTemplate {
    /// The image's asset path, relative to `assets/`. A material that fills
    /// the layer's input can have one of its own instead ([`OwnImages`]).
    image: String,
    color: LayerColor,
}

enum LayerColor {
    Palette(Palette),
    Material { id: String, role: Option<String> },
    Input { name: String, role: Option<String> },
}

impl LayerColor {
    /// What a material's `images` call the layer, if a material fills it:
    /// its role, or its input without one.
    fn layer_name(&self) -> Option<&str> {
        match self {
            LayerColor::Input { name, role } => Some(role.as_deref().unwrap_or(name)),
            _ => None,
        }
    }
}

/// A material's own images for one texture, as asset paths.
pub(super) enum OwnImages {
    /// For the one layer it colors.
    One(String),
    /// By [`LayerColor::layer_name`].
    Layers(BTreeMap<String, String>),
}

/// A texture file as a template, and problems that don't stop it loading:
/// an image file that isn't there is reported, and the texture shows the
/// placeholder tile (see `block_texture::build`) until it is.
pub(super) fn template(
    def: &Def<TextureDef>,
    content: &Content,
    textures: &Textures,
) -> Result<(Template, Vec<String>), String> {
    if def.def.layers.is_empty() {
        return Err("a texture needs at least one layer".into());
    }
    let mut problems = Vec::new();
    let mut inputs = BTreeMap::new();
    let mut layer_templates = |defs: &[LayerDef], what: &str| {
        let mut layers = Vec::new();
        for (i, layer) in defs.iter().enumerate() {
            let mut layer =
                layer_template(layer, &def.namespace, content, &textures.dirs, &mut inputs)
                    .map_err(|error| format!("{what} {}: {error}", i + 1))?;
            if let Some(path) = textures.images.get(&layer.image) {
                layer.image.clone_from(path);
            } else {
                problems.push(format!(
                    "{what} {}: there's no {}; the texture shows a placeholder",
                    i + 1,
                    layer.image,
                ));
            }
            layers.push(layer);
        }
        Ok::<_, String>(layers)
    };
    let layers = layer_templates(&def.def.layers, "layer")?;
    let connect = def
        .def
        .connect
        .as_ref()
        .map(|connect| -> Result<ConnectTemplate, String> {
            if def.def.animation.is_some() {
                return Err("a texture that connects can't have an `animation`".into());
            }
            let pieces = match (&connect.pieces, connect.border) {
                (Some(pieces), None) => {
                    if pieces.is_empty() {
                        return Err("`connect`'s `pieces` needs at least one layer".into());
                    }
                    PiecesTemplate::Layers(layer_templates(pieces, "`connect` piece layer")?)
                }
                (None, Some(border)) if (1..=Piece::MAX_BORDER).contains(&border) => {
                    PiecesTemplate::Border(border)
                }
                (None, Some(border)) => {
                    return Err(format!(
                        "`connect`'s `border` is 1 to {} pixels, not {border}",
                        Piece::MAX_BORDER
                    ));
                }
                _ => return Err("give `connect` either `pieces` or a `border`".into()),
            };
            Ok(ConnectTemplate {
                pieces,
                with: connect.with.clone(),
            })
        })
        .transpose()?;
    let tagged = inputs.values().filter(|tag| tag.is_some()).count();
    if tagged > 0 && tagged < inputs.len() {
        return Err("a texture's inputs are all `$name` or all `#tag`, not both".into());
    }
    if !(0.0..=1.0).contains(&def.def.foliage)
        || (def.def.foliage > 0. && def.def.connect.is_some())
    {
        return Err("foliage must be 0 to 1 and cannot mirror a connected texture".into());
    }
    let animation = def.def.animation.map(animation).transpose()?;
    Ok((
        Template {
            foliage: def.def.foliage,
            layers,
            inputs,
            animation,
            connect,
        },
        problems,
    ))
}

/// A texture's `animation`, checked.
fn animation(def: AnimationDef) -> Result<Animation, String> {
    if let Some(frame_time) = def.frame_time
        && !(frame_time.is_finite() && frame_time > 0.0)
    {
        return Err(format!(
            "an animation's `frame_time` is more than 0 seconds, not {frame_time}"
        ));
    }
    if !(def.scroll.is_finite() && def.scroll >= 0.0) {
        return Err(format!(
            "an animation's `scroll` is 0 or more, not {}",
            def.scroll
        ));
    }
    if let Some(f) = def.flicker
        && !((1..=16).contains(&f.rows)
            && (0.0..=4.0).contains(&f.glow)
            && 0.0 < f.rate
            && f.rate <= 10.0)
    {
        return Err("invalid `flicker`: need rows 1 to 16, glow 0 to 4 and 0 < rate <= 10".into());
    }
    Ok(Animation {
        frame_time: def.frame_time,
        blend: def.blend,
        scroll: def.scroll,
        flicker: def.flicker,
    })
}

fn layer_template(
    layer: &LayerDef,
    namespace: &str,
    content: &Content,
    dirs: &HashMap<String, String>,
    inputs: &mut BTreeMap<String, Option<Vec<String>>>,
) -> Result<LayerTemplate, String> {
    let image = image_path(&qualify(&layer.image, namespace)?, dirs)?;
    let role = layer.role.clone();
    let mut input = |name: &str, tag: Option<Vec<String>>| {
        check_name(name).map_err(|error| format!("input {error}"))?;
        if inputs.get(name).is_some_and(|t| *t != tag) {
            return Err(format!(
                "`${name}` and `#{name}` can't both be inputs, nor `#{name}` two lists of tags"
            ));
        }
        inputs.insert(name.to_owned(), tag);
        Ok(LayerColor::Input {
            name: name.into(),
            role: role.clone(),
        })
    };
    let color = match (&layer.material, &layer.palette) {
        (Some(material), None) => {
            if material.values().is_empty() {
                return Err("a layer's `material` can't be an empty list".into());
            }
            let tags: Option<Vec<String>> = (material.values().iter())
                .map(|value| value.strip_prefix('#').map(str::to_owned))
                .collect();
            let (first, many) = (&material.values()[0], material.values().len() > 1);
            if let Some(tags) = tags {
                for tag in &tags {
                    check_name(tag).map_err(|error| format!("tag {error}"))?;
                }
                input(&tags[0].clone(), Some(tags))?
            } else if many {
                return Err(
                    "a layer's `material` is one material or input, or a list of `#tag`s".into(),
                );
            } else if let Some(name) = first.strip_prefix('$') {
                input(name, None)?
            } else {
                let material = first;
                let id = qualify(material, namespace)?;
                if !content.materials.contains_key(&id) {
                    return Err(format!("no material `{id}`"));
                }
                LayerColor::Material { id, role }
            }
        }
        (None, Some(colors)) if role.is_none() => LayerColor::Palette(palette(colors)?),
        (None, Some(_)) => return Err("`role` is for layers with a `material`".into()),
        _ => return Err("give a layer either a `material` or a `palette`".into()),
    };
    Ok(LayerTemplate { image, color })
}

/// The asset path of image `id` (`mod:name`).
pub(super) fn image_path(id: &str, dirs: &HashMap<String, String>) -> Result<String, String> {
    let (image_mod, name) = id
        .split_once(':')
        .ok_or_else(|| format!("image `{id}` has no mod"))?;
    let dir = dirs
        .get(image_mod)
        .ok_or_else(|| format!("image `{id}`: no mod `{image_mod}` is loaded"))?;
    Ok(format!("{dir}/images/{name}.png"))
}

/// The most tiles the game has room for: every tile is a layer of one
/// texture array, and 2048 layers is what GPUs commonly allow.
pub const MAX_TILES: usize = 2048;

/// The texture templates, and the tiles baked from them so far (in
/// [`Content::textures`]).
#[derive(Default)]
pub(super) struct Textures {
    pub(super) templates: HashMap<String, Template>,
    /// Every image, by asset path.
    pub(super) images: HashMap<String, String>,
    /// Each mod's folder, by namespace.
    pub(super) dirs: HashMap<String, String>,
    /// Materials' own images, by material and then texture.
    pub(super) own_images: HashMap<String, BTreeMap<String, OwnImages>>,
}

impl Textures {
    /// Takes in a material's `images`, once every template is in and before
    /// any texture is baked. Those that name no texture, or no layer of it
    /// the material can color, are left out, and come back as problems, as
    /// do images that are missing (whose tiles show the placeholder).
    pub(super) fn add_own_images(
        &mut self,
        def: &Def<MaterialDef>,
        content: &Content,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let mut own = BTreeMap::new();
        for (texture, images) in &def.def.images {
            match self.own_images(texture, images, def, content) {
                Ok((id, mut images)) => {
                    let paths: Vec<&mut String> = match &mut images {
                        OwnImages::One(path) => vec![path],
                        OwnImages::Layers(paths) => paths.values_mut().collect(),
                    };
                    for path in paths {
                        if let Some(actual) = self.images.get(path) {
                            path.clone_from(actual);
                        } else {
                            problems.push(format!(
                                "`images`: `{texture}`: there's no {path}; the tiles that use it show a placeholder"
                            ));
                        }
                    }
                    own.insert(id, images);
                }
                Err(error) => problems.push(format!("`images`: `{texture}`: {error}")),
            }
        }
        self.own_images.insert(def.id.clone(), own);
        problems
    }

    /// One texture's entry of a material's `images`, checked: the texture's
    /// id and the images' paths.
    fn own_images(
        &self,
        texture: &str,
        images: &LayerImagesDef,
        def: &Def<MaterialDef>,
        content: &Content,
    ) -> Result<(String, OwnImages), String> {
        let id = qualify(texture, &def.namespace)?;
        let template = (self.templates.get(&id)).ok_or_else(|| format!("no texture `{id}`"))?;
        let material = &content.materials[&def.id];
        // The layers whose input takes the material.
        let layers: Vec<&str> = (template.layers.iter())
            .filter(|layer| match &layer.color {
                LayerColor::Input { name, .. } => (template.inputs[name].as_ref())
                    .is_none_or(|tags| tags.iter().any(|tag| material.has_tag(tag))),
                _ => false,
            })
            .filter_map(|layer| layer.color.layer_name())
            .collect();
        let names = (layers.iter().map(|name| format!("`{name}`")))
            .collect::<Vec<_>>()
            .join(", ");
        if layers.is_empty() {
            return Err("none of its layers takes this material".into());
        }
        let path = |image: &str| image_path(&qualify(image, &def.namespace)?, &self.dirs);
        let images = match images {
            LayerImagesDef::One(image) => {
                if layers.len() > 1 {
                    return Err(format!(
                        "the material colors {} of its layers, so say which the image is for ({names})",
                        layers.len()
                    ));
                }
                OwnImages::One(path(image)?)
            }
            LayerImagesDef::Layers(images) => {
                if let Some(name) = images.keys().find(|name| !layers.contains(&name.as_str())) {
                    return Err(format!(
                        "the material colors no layer `{name}` of it, only {names}"
                    ));
                }
                let paths = (images.iter())
                    .map(|(name, image)| Ok((name.clone(), path(image)?)))
                    .collect::<Result<_, String>>()?;
                OwnImages::Layers(paths)
            }
        };
        Ok((id, images))
    }

    /// The image of a layer of texture `id`: the own one of the material
    /// that fills it, or the layer's.
    fn image(
        &self,
        id: &str,
        layer: &LayerTemplate,
        materials: &BTreeMap<String, String>,
    ) -> String {
        let own = match &layer.color {
            LayerColor::Input { name, .. } => (self.own_images.get(&materials[name]))
                .and_then(|textures| textures.get(id))
                .and_then(|images| match images {
                    OwnImages::One(path) => Some(path),
                    OwnImages::Layers(paths) => paths.get(layer.color.layer_name()?),
                }),
            _ => None,
        };
        own.unwrap_or(&layer.image).clone()
    }

    /// Bakes texture `id` for every combination its inputs can take: none
    /// for a texture without inputs, every combination of tagged materials
    /// for one whose inputs are `#tag`s. Every tile is made or none is.
    pub(super) fn bake_all(&self, id: &str, content: &mut Content) -> Result<(), String> {
        let template = &self.templates[id];
        if !template.inputs.is_empty() && !template.permutes() {
            return Ok(());
        }
        let choices: Vec<(&String, Vec<&String>)> = template
            .inputs
            .iter()
            .map(|(name, tag)| {
                let tags = tag.as_deref().unwrap_or_default();
                let materials = content
                    .materials
                    .iter()
                    .filter(|(_, material)| tags.iter().any(|tag| material.has_tag(tag)))
                    .map(|(id, _)| id)
                    .collect();
                (name, materials)
            })
            .collect();
        let room = MAX_TILES.saturating_sub(content.textures.len());
        let count = choices
            .iter()
            .try_fold(1usize, |n, (_, m)| n.checked_mul(m.len()))
            .filter(|&count| count <= room)
            .ok_or_else(|| {
                format!(
                    "its combinations make more tiles than there's room for: {room} more of the game's {MAX_TILES}"
                )
            })?;
        // Each combination, the last input changing fastest.
        let combinations: Vec<BTreeMap<String, String>> = (0..count)
            .map(|n| {
                let mut rest = n;
                let mut materials = BTreeMap::new();
                for (name, options) in choices.iter().rev() {
                    materials.insert((*name).clone(), options[rest % options.len()].clone());
                    rest /= options.len();
                }
                materials
            })
            .collect();
        for materials in &combinations {
            self.bake(id, materials, content)?;
        }
        Ok(())
    }

    /// The layer of texture `id` with these materials for its inputs,
    /// baking it if nothing has used that combination yet.
    fn bake(
        &self,
        id: &str,
        materials: &BTreeMap<String, String>,
        content: &mut Content,
    ) -> Result<u32, String> {
        let key = texture_key(id, materials);
        if let Some(layer) = content.texture(&key) {
            return Ok(layer);
        }
        let template = self
            .templates
            .get(id)
            .ok_or_else(|| format!("no texture `{id}`"))?;
        if let Some((input, tag)) = template
            .inputs
            .iter()
            .find(|(i, _)| !materials.contains_key(*i))
        {
            let sigil = if tag.is_some() { '#' } else { '$' };
            return Err(format!(
                "texture `{id}` needs a material for `{sigil}{input}`"
            ));
        }
        for (input, material) in materials {
            let tag = template
                .inputs
                .get(input)
                .ok_or_else(|| format!("texture `{id}` has no input `{input}`"))?;
            let found = content
                .materials
                .get(material)
                .ok_or_else(|| format!("no material `{material}`"))?;
            if let Some(tags) = tag
                && !tags.iter().any(|tag| found.has_tag(tag))
            {
                let tags: Vec<String> = tags.iter().map(|tag| format!("`#{tag}`")).collect();
                return Err(format!(
                    "texture `{id}` input `{input}` takes {} materials, and `{material}` isn't one",
                    tags.join(" or ")
                ));
            }
        }
        if content.textures.len() >= MAX_TILES {
            return Err(format!("there's no room for more than {MAX_TILES} tiles"));
        }
        let layers = self.layers(id, &template.layers, materials, content)?;
        let connect = match &template.connect {
            None => None,
            Some(connect) => Some(Connect {
                pieces: match &connect.pieces {
                    PiecesTemplate::Layers(pieces) => {
                        ConnectPieces::Layers(
                            // Its pieces are strips, which no material has
                            // its own of.
                            self.colored(pieces, materials, content, |layer| layer.image.clone())?,
                        )
                    }
                    PiecesTemplate::Border(border) => ConnectPieces::Border(*border),
                },
                // Filled in once the blocks are in (`resolve_with`).
                with: Vec::new(),
            }),
        };
        let layer = content.textures.len() as u32;
        content.textures.push(Texture {
            id: key.clone(),
            template: id.into(),
            layers,
            cutout: false,
            foliage: template.foliage,
            animation: template.animation,
            connect,
        });
        content.texture_index.insert(key, layer);
        Ok(layer)
    }

    /// Texture `id`'s layers with these materials for their inputs, and the
    /// images those have of their own for it.
    fn layers(
        &self,
        id: &str,
        layers: &[LayerTemplate],
        materials: &BTreeMap<String, String>,
        content: &Content,
    ) -> Result<Vec<TextureLayer>, String> {
        self.colored(layers, materials, content, |layer| {
            self.image(id, layer, materials)
        })
    }

    /// Layers with these materials for their inputs, and the image `image`
    /// gives for each.
    fn colored(
        &self,
        layers: &[LayerTemplate],
        materials: &BTreeMap<String, String>,
        content: &Content,
        image: impl Fn(&LayerTemplate) -> String,
    ) -> Result<Vec<TextureLayer>, String> {
        layers
            .iter()
            .map(|layer| {
                let image = image(layer);
                let (material, role) = match &layer.color {
                    LayerColor::Palette(palette) => {
                        return Ok(TextureLayer {
                            image,
                            palette: *palette,
                        });
                    }
                    LayerColor::Material { id, role } => (id, role),
                    LayerColor::Input { name, role } => (&materials[name], role),
                };
                let material = content
                    .materials
                    .get(material)
                    .ok_or_else(|| format!("no material `{material}`"))?;
                Ok(TextureLayer {
                    image,
                    palette: material.palette_for(role.as_deref()),
                })
            })
            .collect()
    }

    /// Works out texture `id`'s `connect.with` now the blocks are in, for
    /// every tile baked from it. Ids without a mod are `namespace`'s.
    pub(super) fn resolve_with(
        &self,
        id: &str,
        namespace: &str,
        content: &mut Content,
    ) -> Result<(), String> {
        let Some(with) = self
            .templates
            .get(id)
            .and_then(|template| template.connect.as_ref())
            .and_then(|connect| connect.with.as_ref())
        else {
            return Ok(());
        };
        let states: Vec<BlockState> = matcher::block_states(with, namespace, content)
            .map_err(|error| format!("`connect`'s `with`: {error}"))?;
        for texture in &mut content.textures {
            if texture.template == id
                && let Some(connect) = &mut texture.connect
            {
                connect.with = states.clone();
            }
        }
        Ok(())
    }

    /// Bakes a reference from a block or item, with `{property}` filled
    /// in from `values`.
    pub(super) fn bake_ref(
        &self,
        texture: &TextureRef,
        values: &[(String, String)],
        namespace: &str,
        content: &mut Content,
    ) -> Result<u32, String> {
        let (id, materials) = match texture {
            TextureRef::Id(id) => (id, None),
            TextureRef::Bound(bound) => (&bound.texture, Some(&bound.materials)),
        };
        let id = qualify(&fill(id, values)?, namespace)?;
        let materials = materials
            .into_iter()
            .flatten()
            .map(|(input, material)| {
                let material = qualify(&fill(material, values)?, namespace)?;
                Ok((input.clone(), material))
            })
            .collect::<Result<_, String>>()?;
        self.bake(&id, &materials, content)
    }
}

/// A baked texture's id: the texture's, with its inputs' materials, as in
/// `defaria:log_side(bark=defaria:hushwood)`.
fn texture_key(id: &str, materials: &BTreeMap<String, String>) -> String {
    if materials.is_empty() {
        return id.into();
    }
    let inputs: Vec<String> = materials.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{id}({})", inputs.join(","))
}

#[cfg(test)]
mod tests;
