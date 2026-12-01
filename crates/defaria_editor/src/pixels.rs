//! The pixel editor: a layer image painted in its gray levels, beside the
//! image colored by a material's palette, tiled to check its seams, and
//! the textures that use it, as the game draws them.

use std::borrow::Cow;

use bevy::color::ColorToPacked;
use bevy_egui::egui::{
    self, Color32, ComboBox, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, vec2,
};
use defaria_client::block_texture::TILE_SIZE;
use defaria_core::content::{Content, DefKind, Texture, palette::Palette};

use crate::{
    editor::Editor,
    form::ERROR,
    image::{ImageDoc, Ink, MAX_FRAMES, SIZE, levels},
    preview::{self, Previews},
    project::FileRef,
    refs::{RefIndex, RefKind},
};

/// What paints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Pencil,
    Eraser,
    Fill,
    Line,
    Rectangle,
    Picker,
}

impl Tool {
    const ALL: [Tool; 6] = [
        Tool::Pencil,
        Tool::Eraser,
        Tool::Fill,
        Tool::Line,
        Tool::Rectangle,
        Tool::Picker,
    ];

    fn label(self) -> &'static str {
        match self {
            Tool::Pencil => "Pencil",
            Tool::Eraser => "Eraser",
            Tool::Fill => "Fill",
            Tool::Line => "Line",
            Tool::Rectangle => "Rectangle",
            Tool::Picker => "Pick",
        }
    }
}

/// The pixel editor's settings and what it's in the middle of.
pub struct PixelState {
    pub tool: Tool,
    pub ink: Ink,
    /// Points a pixel takes on the canvas.
    pub zoom: f32,
    pub grid: bool,
    /// The frame of a strip being painted.
    pub frame: u32,
    /// The material whose palette colors the previews (its id), and which
    /// of its palettes (`None` for its main one).
    pub material: Option<String>,
    pub role: Option<String>,
    /// The image the material was picked for: another image picks again.
    material_for: Option<FileRef>,
    /// Whether the material was picked by hand; if not, it follows the
    /// textures that use the image (which a check can change, as after a
    /// rename).
    material_chosen: bool,
    /// Whether the canvas shows the colors rather than the grays.
    pub colored: bool,
    /// Where a drag began, and the last pixel it painted.
    drag: Option<((i32, i32), (i32, i32))>,
}

impl PixelState {
    /// Colors the previews of `image` with material `id`'s main palette.
    pub fn choose_material(&mut self, id: String, image: FileRef) {
        self.material = Some(id);
        self.role = None;
        self.material_for = Some(image);
        self.material_chosen = true;
    }
}

impl Default for PixelState {
    fn default() -> Self {
        Self {
            tool: Tool::Pencil,
            ink: Ink::Level(4),
            zoom: 24.0,
            grid: true,
            frame: 0,
            material: None,
            role: None,
            material_for: None,
            material_chosen: false,
            colored: false,
            drag: None,
        }
    }
}

/// Draws the pixel editor for `file`. Returns a file to open, if one of
/// the textures using it was clicked.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    editor: &mut Editor,
    file: &FileRef,
    state: &mut PixelState,
    previews: &mut Previews,
    content: Option<&Content>,
    refs: &RefIndex,
    now: f64,
) -> Option<FileRef> {
    let asset_path = Previews::asset_path(editor, file);
    let palette = content.and_then(|content| chosen_palette(content, state));
    // The textures using it, as they were before this frame's painting.
    let using: Vec<(&Texture, Vec<Vec<u8>>)> = content
        .map(|content| {
            preview::textures_using(content, &asset_path)
                .into_iter()
                .map(|texture| (texture, previews.frames(editor, texture)))
                .collect()
        })
        .unwrap_or_default();
    let image = editor.images.get_mut(file)?;
    state.frame = state.frame.min(image.frames() - 1);
    let mut changed = false;
    toolbar(ui, image, state, palette.as_ref(), &mut changed);
    let strays = image.stray_pixels();
    if strays > 0 {
        ui.label(
            RichText::new(format!(
                "{strays} pixels aren't one of the gray levels or clear: the game won't load this image."
            ))
            .color(ERROR),
        );
    }
    ui.separator();
    let mut open = None;
    ui.horizontal_top(|ui| {
        changed |= canvas(ui, image, state, palette.as_ref());
        ui.separator();
        ui.vertical(|ui| {
            open = side(
                ui,
                image,
                state,
                previews,
                content,
                refs,
                palette.as_ref(),
                &using,
                &asset_path,
                now,
            );
        });
    });
    if changed {
        editor.image_changed();
    }
    open
}

fn toolbar(
    ui: &mut Ui,
    image: &mut ImageDoc,
    state: &mut PixelState,
    palette: Option<&Palette>,
    changed: &mut bool,
) {
    ui.horizontal_wrapped(|ui| {
        for tool in Tool::ALL {
            ui.selectable_value(&mut state.tool, tool, tool.label());
        }
        ui.separator();
        for ink in levels().chain([Ink::Clear]) {
            let selected = state.ink == ink;
            let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            paint_pixel(ui, rect, ink.rgba(), palette.filter(|_| state.colored));
            let stroke = if selected {
                Stroke::new(2.0, ui.visuals().selection.stroke.color)
            } else {
                Stroke::new(1.0, Color32::from_gray(70))
            };
            ui.painter()
                .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
            let tip = match ink {
                Ink::Level(level) => format!("Gray level {level}"),
                Ink::Clear => "Clear".to_string(),
            };
            if response.on_hover_text(tip).clicked() {
                state.ink = ink;
                if state.tool == Tool::Eraser || state.tool == Tool::Picker {
                    state.tool = Tool::Pencil;
                }
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Slider::new(&mut state.zoom, 8.0..=40.0).text("zoom"));
        ui.checkbox(&mut state.grid, "Grid");
        ui.checkbox(&mut state.colored, "Paint in color")
            .on_hover_text("Show the canvas colored by the preview's palette");
        ui.separator();
        let frames = image.frames();
        ui.label(format!("Frame {} of {frames}", state.frame + 1));
        if ui
            .add_enabled(state.frame > 0, egui::Button::new("⏴").small())
            .clicked()
        {
            state.frame -= 1;
        }
        if ui
            .add_enabled(state.frame + 1 < frames, egui::Button::new("⏵").small())
            .clicked()
        {
            state.frame += 1;
        }
        if ui
            .add_enabled(frames < MAX_FRAMES, egui::Button::new("+ Frame").small())
            .on_hover_text("Add a copy of this frame after it")
            .clicked()
        {
            image.checkpoint();
            if image.duplicate_frame(state.frame) {
                state.frame += 1;
                *changed = true;
            }
        }
        if ui
            .add_enabled(frames > 1, egui::Button::new("− Frame").small())
            .on_hover_text("Remove this frame")
            .clicked()
        {
            image.checkpoint();
            *changed |= image.remove_frame(state.frame);
            state.frame = state.frame.min(image.frames() - 1);
        }
    });
}

/// The canvas: the frame being painted, a pixel `zoom` points square.
fn canvas(
    ui: &mut Ui,
    image: &mut ImageDoc,
    state: &mut PixelState,
    palette: Option<&Palette>,
) -> bool {
    let size = SIZE as f32 * state.zoom;
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
    let top = (state.frame * SIZE) as i32;
    let pixel_at = |pos: Pos2| -> (i32, i32) {
        let x = ((pos.x - rect.min.x) / state.zoom).floor() as i32;
        let y = ((pos.y - rect.min.y) / state.zoom).floor() as i32;
        (
            x.clamp(0, SIZE as i32 - 1),
            top + y.clamp(0, SIZE as i32 - 1),
        )
    };
    let mut changed = false;
    // The pixel under the pointer: painting stops at the canvas's edge,
    // and a line or rectangle's end keeps to it.
    let pointer = response
        .interact_pointer_pos()
        .filter(|pos| rect.contains(*pos))
        .map(pixel_at);
    let clamped = response.interact_pointer_pos().map(pixel_at);
    let ink = if state.tool == Tool::Eraser {
        Ink::Clear
    } else {
        state.ink
    };
    match state.tool {
        Tool::Pencil | Tool::Eraser => {
            if let Some(at) = pointer
                && (response.drag_started()
                    || response.clicked()
                    || response.is_pointer_button_down_on())
            {
                match state.drag {
                    None => {
                        image.checkpoint();
                        changed |= image.paint(at.0, at.1, ink);
                        state.drag = Some((at, at));
                    }
                    Some((start, last)) => {
                        if last != at {
                            image.line(last, at, ink);
                            changed = true;
                        }
                        state.drag = Some((start, at));
                    }
                }
            }
        }
        Tool::Fill => {
            if let Some(at) = pointer
                && response.clicked()
            {
                image.checkpoint();
                image.fill(at.0, at.1, state.ink);
                changed = image.keep_checkpoint();
            }
        }
        Tool::Picker => {
            if let Some(at) = pointer
                && response.clicked()
                && let Some(ink) = Ink::of(image.get(at.0 as u32, at.1 as u32))
            {
                state.ink = ink;
            }
        }
        Tool::Line | Tool::Rectangle => {
            if let Some(at) = clamped {
                if response.drag_started()
                    || state.drag.is_none() && response.is_pointer_button_down_on()
                {
                    state.drag = Some((at, at));
                } else if let Some((start, _)) = state.drag {
                    state.drag = Some((start, at));
                }
            }
        }
    }
    let released = !response.is_pointer_button_down_on() && !response.dragged();
    if released && let Some((start, end)) = state.drag.take() {
        match state.tool {
            Tool::Line => {
                image.checkpoint();
                image.line(start, end, state.ink);
                changed = true;
            }
            Tool::Rectangle => {
                image.checkpoint();
                image.rectangle(start, end, state.ink);
                changed = true;
            }
            // A stroke that painted nothing leaves no undo step.
            Tool::Pencil | Tool::Eraser => {
                image.keep_checkpoint();
            }
            Tool::Fill | Tool::Picker => {}
        }
    }
    // What a line or rectangle would paint, drawn over the canvas: on a
    // copy of the pixels, made only while one is being dragged.
    let shown = match (state.drag, state.tool) {
        (Some((start, end)), Tool::Line | Tool::Rectangle) => {
            let mut shown = image.pixels_only();
            if state.tool == Tool::Line {
                shown.line(start, end, state.ink);
            } else {
                shown.rectangle(start, end, state.ink);
            }
            Cow::Owned(shown)
        }
        _ => Cow::Borrowed(&*image),
    };
    let colors = palette.filter(|_| state.colored);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let min = rect.min + vec2(x as f32, y as f32) * state.zoom;
            let cell = Rect::from_min_size(min, vec2(state.zoom, state.zoom));
            paint_pixel(ui, cell, shown.get(x, top as u32 + y), colors);
        }
    }
    if state.grid {
        let stroke = Stroke::new(1.0, Color32::from_black_alpha(60));
        for i in 0..=SIZE {
            let offset = i as f32 * state.zoom;
            ui.painter()
                .vline(rect.min.x + offset, rect.y_range(), stroke);
            ui.painter()
                .hline(rect.x_range(), rect.min.y + offset, stroke);
        }
    }
    if let Some(hover) = response.hover_pos() {
        let (x, y) = pixel_at(hover);
        let text = match Ink::of(image.get(x as u32, y as u32)) {
            Some(Ink::Level(level)) => format!("{x}, {} — gray level {level}", y - top),
            Some(Ink::Clear) => format!("{x}, {} — clear", y - top),
            None => format!("{x}, {} — not a gray level", y - top),
        };
        response.on_hover_text_at_pointer(text);
    }
    changed
}

/// Paints one pixel's square: a checkerboard behind what's see-through,
/// and its gray, or the palette's color for its level.
fn paint_pixel(ui: &Ui, rect: Rect, rgba: [u8; 4], palette: Option<&Palette>) {
    let painter = ui.painter();
    if rgba[3] < 255 {
        let half = rect.width() / 2.0;
        painter.rect_filled(rect, 0.0, Color32::from_gray(90));
        for (dx, dy) in [(0.0, 0.0), (half, half)] {
            let square = Rect::from_min_size(rect.min + vec2(dx, dy), vec2(half, half));
            painter.rect_filled(square, 0.0, Color32::from_gray(60));
        }
    }
    let [r, g, b, a] = color_of(rgba, palette);
    painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(r, g, b, a));
}

/// A pixel's color: its gray, or what `palette` gives its level.
fn color_of(rgba: [u8; 4], palette: Option<&Palette>) -> [u8; 4] {
    match (palette, Ink::of(rgba)) {
        (Some(palette), Some(Ink::Level(level))) => {
            let color = palette.color(level as usize).to_u8_array();
            [color[0], color[1], color[2], rgba[3]]
        }
        _ => rgba,
    }
}

/// The material, and its palette's role, that colors the image at
/// `asset_path` in the first texture using it; or the first material, if
/// none does.
fn default_material(content: &Content, asset_path: &str) -> (Option<String>, Option<String>) {
    let palettes = preview::textures_using(content, asset_path)
        .into_iter()
        .flat_map(|texture| &texture.layers)
        .filter(|layer| layer.image == asset_path)
        .map(|layer| layer.palette);
    for palette in palettes {
        for (id, material) in &content.materials {
            if material.palette == palette {
                return (Some(id.clone()), None);
            }
            if let Some((role, _)) = material.palettes.iter().find(|(_, p)| **p == palette) {
                return (Some(id.clone()), Some(role.clone()));
            }
        }
    }
    (content.materials.keys().next().cloned(), None)
}

/// The palette the previews color the image with.
fn chosen_palette(content: &Content, state: &PixelState) -> Option<Palette> {
    let material = content.materials.get(state.material.as_ref()?)?;
    Some(match &state.role {
        Some(role) => material
            .palettes
            .get(role)
            .copied()
            .unwrap_or(material.palette),
        None => material.palette,
    })
}

/// The previews beside the canvas, and the textures that use the image.
#[allow(clippy::too_many_arguments)]
fn side(
    ui: &mut Ui,
    image: &ImageDoc,
    state: &mut PixelState,
    previews: &mut Previews,
    content: Option<&Content>,
    refs: &RefIndex,
    palette: Option<&Palette>,
    using: &[(&Texture, Vec<Vec<u8>>)],
    image_path: &str,
    now: f64,
) -> Option<FileRef> {
    let Some(content) = content else {
        ui.spinner();
        return None;
    };
    if state.material_for.as_ref() != Some(&image.file) {
        state.material_for = Some(image.file.clone());
        state.material_chosen = false;
    }
    if !state.material_chosen
        || state
            .material
            .as_ref()
            .is_none_or(|id| !content.materials.contains_key(id))
    {
        (state.material, state.role) = default_material(content, image_path);
        state.material_chosen = false;
    }
    ui.horizontal(|ui| {
        ui.label("Colored by");
        ComboBox::from_id_salt("preview material")
            .selected_text(state.material.clone().unwrap_or_default())
            .show_ui(ui, |ui| {
                for id in content.materials.keys() {
                    if ui
                        .selectable_label(state.material.as_ref() == Some(id), id)
                        .clicked()
                    {
                        state.material = Some(id.clone());
                        state.role = None;
                        state.material_chosen = true;
                    }
                }
            });
        let roles: Vec<String> = state
            .material
            .as_ref()
            .and_then(|id| content.materials.get(id))
            .map(|material| material.palettes.keys().cloned().collect())
            .unwrap_or_default();
        if !roles.is_empty() {
            ComboBox::from_id_salt("preview role")
                .selected_text(state.role.clone().unwrap_or_else(|| "main".into()))
                .show_ui(ui, |ui| {
                    let mut picked = ui.selectable_value(&mut state.role, None, "main").clicked();
                    for role in roles {
                        picked |= ui
                            .selectable_value(&mut state.role, Some(role.clone()), role)
                            .clicked();
                    }
                    if picked {
                        state.material_chosen = true;
                    }
                });
        }
    });
    let tile = (TILE_SIZE * TILE_SIZE) as usize;
    let top = (state.frame * SIZE * SIZE) as usize;
    let colored: Vec<u8> = image.pixels[top..top + tile]
        .iter()
        .flat_map(|pixel| color_of(*pixel, palette))
        .collect();
    ui.horizontal(|ui| {
        previews.tile(ui, "pixels colored", &colored, 128.0, 1);
        previews
            .tile(ui, "pixels tiled", &colored, 48.0, 3)
            .on_hover_text("Tiled, to see its seams");
    });
    ui.add_space(8.0);
    ui.strong(match using.len() {
        0 => "No texture uses it".to_string(),
        1 => "Used by 1 texture".to_string(),
        n => format!("Used by {n} textures"),
    });
    let mut open = None;
    ScrollArea::vertical()
        .id_salt("textures using")
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (texture, frames) in using {
                    let frame = preview::frame_at(texture, frames.len(), now);
                    let response = previews
                        .tile(
                            ui,
                            &format!("using {}", texture.id),
                            &frames[frame],
                            48.0,
                            1,
                        )
                        .on_hover_text(&texture.id);
                    if response.clicked() {
                        let template = (RefKind::Def(DefKind::Textures), texture.template.clone());
                        open = refs.defs.get(&template).cloned();
                    }
                }
            });
        });
    if image.frames() > 1 {
        ui.ctx().request_repaint();
    }
    open
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{TEST_MODS_DIR, assets_dir};

    use super::*;
    use crate::project::Project;

    /// An image a texture colors is shown in that texture's material, or
    /// the role of it the texture names; one no texture uses in the
    /// first material.
    #[test]
    fn previews_default_to_the_material_a_texture_gives() {
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let content = crate::check::load(&project, &[]);
        let layer = content
            .textures
            .iter()
            .flat_map(|texture| &texture.layers)
            .find(|layer| layer.image.ends_with("log_side.png"))
            .unwrap();
        let (material, role) = default_material(&content, &layer.image);
        let material = &content.materials[&material.unwrap()];
        let palette = match &role {
            Some(role) => material.palettes[role],
            None => material.palette,
        };
        assert!(palette == layer.palette);
        assert_eq!(
            default_material(&content, "nothing.png").0.as_ref(),
            content.materials.keys().next()
        );
    }
}
