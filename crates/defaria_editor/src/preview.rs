//! Textures drawn as the game draws them, for the editor's previews: the
//! content from the loader's latest check, its layer images read from disk
//! (or from the pixel editor, while they have unsaved changes), colored
//! and stacked by the game's own `block_texture`.

use std::{collections::HashMap, path::PathBuf, time::SystemTime};

use bevy::{
    asset::RenderAssetUsages,
    image::{CompressedImageFormats, ImageSampler, ImageType},
    prelude::Image,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use bevy_egui::egui::{self, ColorImage, Context, TextureHandle, TextureOptions};
use defaria_client::block_texture::{self, TILE_SIZE};
use defaria_core::content::{Content, Texture};

use crate::{editor::Editor, project::FileRef};

/// What the previews keep between frames.
#[derive(Default)]
pub struct Previews {
    /// Layer images read from disk, by asset path, with when the file
    /// changed.
    disk: HashMap<String, (Option<SystemTime>, Option<Image>)>,
    /// egui textures, by name, with the pixels they hold.
    thumbs: HashMap<String, (Vec<u8>, TextureHandle)>,
}

impl Previews {
    /// The asset path of an image in the project, as textures name it.
    pub fn asset_path(editor: &Editor, file: &FileRef) -> String {
        format!("{}/{}/{}", editor.project.label, file.module, file.path)
    }

    /// The project file an asset path is, if it's one.
    pub fn file_of(editor: &Editor, asset_path: &str) -> Option<FileRef> {
        FileRef::parse(
            asset_path
                .strip_prefix(&editor.project.label)?
                .strip_prefix('/')?,
        )
    }

    fn disk_path(editor: &Editor, asset_path: &str) -> Option<PathBuf> {
        Some(editor.project.path_of(&Self::file_of(editor, asset_path)?))
    }

    /// The layer image at `asset_path`: the pixel editor's if it's open
    /// there with changes, or else the file's.
    pub fn image(&mut self, editor: &Editor, asset_path: &str) -> Option<Image> {
        if let Some(file) = Self::file_of(editor, asset_path)
            && let Some(open) = editor.images.get(&file)
            && open.dirty()
        {
            let bytes: Vec<u8> = open.pixels.iter().flatten().copied().collect();
            return Some(Image::new(
                Extent3d {
                    width: crate::image::SIZE,
                    height: open.height,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                bytes,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            ));
        }
        let path = Self::disk_path(editor, asset_path)?;
        let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let cached = self
            .disk
            .get(asset_path)
            .filter(|(when, _)| *when == modified);
        if let Some((_, image)) = cached {
            return image.clone();
        }
        let image = std::fs::read(&path).ok().and_then(|bytes| {
            Image::from_buffer(
                &bytes,
                ImageType::Extension("png"),
                CompressedImageFormats::NONE,
                true,
                ImageSampler::Default,
                RenderAssetUsages::default(),
            )
            .ok()
        });
        self.disk
            .insert(asset_path.to_string(), (modified, image.clone()));
        image
    }

    /// `texture`'s frames as the game draws them: each [`TILE_SIZE`]-square
    /// sRGB RGBA8 pixels. A texture that can't be built is the game's
    /// magenta and black checkerboard.
    pub fn frames(&mut self, editor: &Editor, texture: &Texture) -> Vec<Vec<u8>> {
        let images: HashMap<&str, Image> = texture
            .layers
            .iter()
            .filter_map(|layer| Some((layer.image.as_str(), self.image(editor, &layer.image)?)))
            .collect();
        let (mut frames, _) =
            block_texture::frames(std::slice::from_ref(texture), |path| images.get(path));
        frames
            .pop()
            .unwrap_or_else(|| vec![block_texture::placeholder()])
    }

    /// An egui texture named `name` holding `pixels` (`width` × `height`
    /// sRGB RGBA8), drawn with sharp pixels.
    pub fn thumb(
        &mut self,
        ctx: &Context,
        name: &str,
        width: usize,
        height: usize,
        pixels: &[u8],
    ) -> TextureHandle {
        if let Some((held, handle)) = self.thumbs.get_mut(name) {
            if held != pixels {
                handle.set(
                    ColorImage::from_rgba_unmultiplied([width, height], pixels),
                    TextureOptions::NEAREST,
                );
                *held = pixels.to_vec();
            }
            return handle.clone();
        }
        let handle = ctx.load_texture(
            name,
            ColorImage::from_rgba_unmultiplied([width, height], pixels),
            TextureOptions::NEAREST,
        );
        self.thumbs
            .insert(name.to_string(), (pixels.to_vec(), handle.clone()));
        handle
    }

    /// Shows one tile's pixels `size` points square, `repeat` times across
    /// and down.
    pub fn tile(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        pixels: &[u8],
        size: f32,
        repeat: usize,
    ) -> egui::Response {
        let tile = TILE_SIZE as usize;
        let side = tile * repeat;
        let mut tiled = Vec::with_capacity(side * side * 4);
        for y in 0..side {
            for _ in 0..repeat {
                let row = (y % tile) * tile * 4;
                tiled.extend_from_slice(&pixels[row..row + tile * 4]);
            }
        }
        let handle = self.thumb(ui.ctx(), name, side, side, &tiled);
        let image = egui::Image::new((handle.id(), egui::vec2(size, size) * repeat as f32));
        ui.add(image.sense(egui::Sense::click()))
    }
}

/// The frame of an animated texture to show at `time` seconds.
pub fn frame_at(texture: &Texture, frames: usize, time: f64) -> usize {
    let frame_time = texture
        .animation
        .and_then(|a| a.frame_time)
        .unwrap_or(0.1)
        .max(0.01) as f64;
    (time / frame_time) as usize % frames.max(1)
}

/// The baked textures made from the texture file `template` (one per
/// material its inputs take).
pub fn textures_of<'a>(content: &'a Content, template: &str) -> Vec<&'a Texture> {
    content
        .textures
        .iter()
        .filter(|t| t.template == template)
        .collect()
}

/// The baked textures with a layer of the image at `asset_path`.
pub fn textures_using<'a>(content: &'a Content, asset_path: &str) -> Vec<&'a Texture> {
    content
        .textures
        .iter()
        .filter(|t| t.layers.iter().any(|layer| layer.image == asset_path))
        .collect()
}

#[cfg(test)]
mod tests {
    use defaria_core::content::mods_dir;

    use super::*;
    use crate::project::Project;

    /// The base game's textures preview from the files, as the game would
    /// build them: no placeholder, and a log's bark is the wood's.
    #[test]
    fn textures_build_from_the_files() {
        let editor = Editor::new(Project::scan(&mods_dir()));
        let content = crate::check::load(&editor.project, &[]);
        let mut previews = Previews::default();
        let placeholder = block_texture::placeholder();
        for texture in &content.textures {
            let frames = previews.frames(&editor, texture);
            assert!(!frames.is_empty());
            assert_ne!(frames[0], placeholder, "{}", texture.id);
        }
        let logs = textures_of(&content, "defaria:log_side");
        assert!(logs.len() >= 3, "{}", logs.len());
        let oak = previews.frames(&editor, logs[0]);
        let birch = previews.frames(&editor, logs[1]);
        assert_ne!(oak, birch);
        let path = Previews::asset_path(&editor, &FileRef::new("defaria", "images/log_side.png"));
        assert_eq!(path, "mods/defaria/images/log_side.png");
        assert!(textures_using(&content, &path).len() >= 3);
    }

    /// The textures using an image show it as it's painted, before it's
    /// saved, and as it was once the painting is undone.
    #[test]
    fn previews_follow_unsaved_painting() {
        use crate::image::Ink;

        let mut editor = Editor::new(Project::scan(
            &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
        ));
        let content = crate::check::load(&editor.project, &[]);
        let image = FileRef::new("fixture", "images/stone.png");
        let path = Previews::asset_path(&editor, &image);
        let texture = textures_using(&content, &path)[0];
        let mut previews = Previews::default();
        let before = previews.frames(&editor, texture);
        editor.open(&image).unwrap();
        let open = editor.current_image().unwrap();
        open.checkpoint();
        for (x, y) in [(0, 0), (5, 5), (9, 3)] {
            open.paint(x, y, Ink::Clear);
        }
        let painted = previews.frames(&editor, texture);
        assert_ne!(painted, before);
        editor.current_image().unwrap().undo();
        assert_eq!(previews.frames(&editor, texture), before);
    }
}
