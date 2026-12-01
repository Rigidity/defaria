//! Layer images as the pixel editor holds them: 16 pixels wide, a 16×16
//! frame or a strip of frames down, each pixel one of the eight gray
//! levels a palette colors (painted solid, though a file's may be partly
//! see-through), or clear (see `docs/modding.md`, "Images").

use std::collections::VecDeque;

use defaria_core::content::palette::{GRAY_LEVELS, gray, level_of};

use crate::project::FileRef;

/// An image's width, and its frames' height.
pub const SIZE: u32 = 16;
/// The most frames a strip may have.
pub const MAX_FRAMES: u32 = defaria_core::content::load::MAX_IMAGE_FRAMES;

/// What a pixel is painted with: a gray level, or clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Level(u8),
    Clear,
}

impl Ink {
    pub fn rgba(self) -> [u8; 4] {
        match self {
            Ink::Level(level) => {
                let value = gray(level as usize);
                [value, value, value, 255]
            }
            Ink::Clear => [0, 0, 0, 0],
        }
    }

    /// What a pixel holds, if it's one a palette can color: clear, or a
    /// gray level (partly see-through, or not).
    pub fn of(rgba: [u8; 4]) -> Option<Ink> {
        match rgba {
            [_, _, _, 0] => Some(Ink::Clear),
            [r, g, b, _] if r == g && g == b => level_of(r).map(|level| Ink::Level(level as u8)),
            _ => None,
        }
    }
}

/// An image open in the pixel editor.
#[derive(Debug, Clone)]
pub struct ImageDoc {
    pub file: FileRef,
    pub height: u32,
    /// RGBA, rows top first.
    pub pixels: Vec<[u8; 4]>,
    /// The PNG's bytes on disk, as last read or saved.
    pub disk: Vec<u8>,
    saved: (u32, Vec<[u8; 4]>),
    undo: Vec<(u32, Vec<[u8; 4]>)>,
    redo: Vec<(u32, Vec<[u8; 4]>)>,
}

impl ImageDoc {
    /// Reads a PNG.
    pub fn read(file: FileRef, bytes: Vec<u8>) -> Result<ImageDoc, String> {
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|error| format!("{file}: {error}"))?
            .to_rgba8();
        let (width, height) = image.dimensions();
        if width != SIZE
            || height == 0
            || !height.is_multiple_of(SIZE)
            || height > SIZE * MAX_FRAMES
        {
            return Err(format!(
                "{file} is {width}×{height}: images are {SIZE} wide, and {SIZE} tall or a strip of {SIZE}-tall frames"
            ));
        }
        let pixels: Vec<[u8; 4]> = image.pixels().map(|pixel| pixel.0).collect();
        Ok(ImageDoc {
            file,
            height,
            saved: (height, pixels.clone()),
            pixels,
            disk: bytes,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    /// A new clear image of `frames` frames.
    pub fn blank(file: FileRef, frames: u32) -> ImageDoc {
        let height = SIZE * frames.clamp(1, MAX_FRAMES);
        let pixels = vec![Ink::Clear.rgba(); (SIZE * height) as usize];
        ImageDoc {
            file,
            height,
            saved: (0, Vec::new()),
            pixels,
            disk: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// The image as PNG bytes.
    pub fn png(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let raw: Vec<u8> = self.pixels.iter().flatten().copied().collect();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut bytes),
            &raw,
            SIZE,
            self.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .expect("an RGBA8 image encodes");
        bytes
    }

    pub fn dirty(&self) -> bool {
        self.saved.0 != self.height || self.saved.1 != self.pixels
    }

    /// Marks it saved as it is, `bytes` being what's on disk.
    pub fn mark_saved(&mut self, bytes: Vec<u8>) {
        self.saved = (self.height, self.pixels.clone());
        self.disk = bytes;
    }

    pub fn frames(&self) -> u32 {
        self.height / SIZE
    }

    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * SIZE + x) as usize]
    }

    /// How many pixels hold a color that isn't a gray level or clear.
    pub fn stray_pixels(&self) -> usize {
        self.pixels
            .iter()
            .filter(|p| Ink::of(**p).is_none())
            .count()
    }

    /// Records the image as it is as an undo step, before a change (a
    /// stroke, a fill).
    pub fn checkpoint(&mut self) {
        self.undo.push((self.height, self.pixels.clone()));
        self.redo.clear();
    }

    /// Keeps the last checkpoint only if the image changed since: a
    /// stroke or fill that changed nothing leaves no undo step. Returns
    /// whether it changed.
    pub fn keep_checkpoint(&mut self) -> bool {
        let unchanged = self
            .undo
            .last()
            .is_some_and(|(height, pixels)| *height == self.height && *pixels == self.pixels);
        if unchanged {
            self.undo.pop();
        }
        !unchanged
    }

    /// A copy of its pixels alone, without its history.
    pub fn pixels_only(&self) -> ImageDoc {
        ImageDoc {
            file: self.file.clone(),
            height: self.height,
            pixels: self.pixels.clone(),
            disk: Vec::new(),
            saved: (0, Vec::new()),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some((height, pixels)) = self.undo.pop() else {
            return false;
        };
        let current = (self.height, std::mem::replace(&mut self.pixels, pixels));
        self.redo.push(current);
        self.height = height;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((height, pixels)) = self.redo.pop() else {
            return false;
        };
        let current = (self.height, std::mem::replace(&mut self.pixels, pixels));
        self.undo.push(current);
        self.height = height;
        true
    }

    /// Paints one pixel (of the whole strip). Returns whether it changed.
    pub fn paint(&mut self, x: i32, y: i32, ink: Ink) -> bool {
        if x < 0 || y < 0 || x >= SIZE as i32 || y >= self.height as i32 {
            return false;
        }
        let pixel = &mut self.pixels[(y as u32 * SIZE + x as u32) as usize];
        let new = ink.rgba();
        let changed = *pixel != new;
        *pixel = new;
        changed
    }

    /// Paints a line of pixels, ends included.
    pub fn line(&mut self, from: (i32, i32), to: (i32, i32), ink: Ink) {
        let (mut x, mut y) = from;
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut error = dx + dy;
        loop {
            self.paint(x, y, ink);
            if (x, y) == to {
                break;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x += sx;
            }
            if doubled <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// Paints a rectangle's outline, corners included.
    pub fn rectangle(&mut self, a: (i32, i32), b: (i32, i32), ink: Ink) {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        self.line((x0, y0), (x1, y0), ink);
        self.line((x0, y1), (x1, y1), ink);
        self.line((x0, y0), (x0, y1), ink);
        self.line((x1, y0), (x1, y1), ink);
    }

    /// Fills the area of pixels the same as `(x, y)` around it, within its
    /// frame.
    pub fn fill(&mut self, x: i32, y: i32, ink: Ink) {
        if x < 0 || y < 0 || x >= SIZE as i32 || y >= self.height as i32 {
            return;
        }
        let target = self.get(x as u32, y as u32);
        if target == ink.rgba() {
            return;
        }
        let frame_top = y / SIZE as i32 * SIZE as i32;
        let mut queue = VecDeque::from([(x, y)]);
        while let Some((x, y)) = queue.pop_front() {
            if x < 0 || x >= SIZE as i32 || y < frame_top || y >= frame_top + SIZE as i32 {
                continue;
            }
            if self.get(x as u32, y as u32) != target {
                continue;
            }
            self.paint(x, y, ink);
            queue.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
        }
    }

    /// Adds a copy of frame `frame` after it.
    pub fn duplicate_frame(&mut self, frame: u32) -> bool {
        if self.frames() >= MAX_FRAMES || frame >= self.frames() {
            return false;
        }
        let start = (frame * SIZE * SIZE) as usize;
        let copy: Vec<[u8; 4]> = self.pixels[start..start + (SIZE * SIZE) as usize].to_vec();
        let at = start + (SIZE * SIZE) as usize;
        self.pixels.splice(at..at, copy);
        self.height += SIZE;
        true
    }

    /// Removes frame `frame`, unless it's the only one.
    pub fn remove_frame(&mut self, frame: u32) -> bool {
        if self.frames() <= 1 || frame >= self.frames() {
            return false;
        }
        let start = (frame * SIZE * SIZE) as usize;
        self.pixels.drain(start..start + (SIZE * SIZE) as usize);
        self.height -= SIZE;
        true
    }
}

/// Every gray level's ink, darkest first.
pub fn levels() -> impl Iterator<Item = Ink> {
    (0..GRAY_LEVELS as u8).map(Ink::Level)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use defaria_core::content::mods_dir;

    use super::*;

    fn doc() -> ImageDoc {
        ImageDoc::blank(FileRef::new("m", "images/x.png"), 1)
    }

    #[test]
    fn inks_are_the_gray_levels_and_clear() {
        for ink in levels().chain([Ink::Clear]) {
            assert_eq!(Ink::of(ink.rgba()), Some(ink));
        }
        assert_eq!(Ink::of([10, 10, 10, 255]), None);
        assert_eq!(Ink::of([36, 0, 0, 255]), None);
        assert_eq!(Ink::of([36, 36, 36, 128]), Some(Ink::Level(1)));
        assert_eq!(Ink::of([1, 2, 3, 0]), Some(Ink::Clear));
    }

    #[test]
    fn the_base_games_images_read_and_write_back() {
        let images = mods_dir().join("defaria/images");
        for entry in fs::read_dir(&images).unwrap().filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "png") {
                continue;
            }
            let doc =
                ImageDoc::read(FileRef::new("defaria", "x.png"), fs::read(&path).unwrap()).unwrap();
            assert_eq!(doc.stray_pixels(), 0, "{}", path.display());
            assert!(!doc.dirty());
            let again = ImageDoc::read(doc.file.clone(), doc.png()).unwrap();
            assert_eq!(again.pixels, doc.pixels, "{}", path.display());
        }
    }

    #[test]
    fn painting_lines_rectangles_and_fills() {
        let mut doc = doc();
        let ink = Ink::Level(7);
        doc.line((0, 0), (15, 15), ink);
        assert!((0..16).all(|i| doc.get(i, i) == ink.rgba()));
        // The diagonal splits the frame: filling below it stops at it.
        doc.fill(0, 15, Ink::Level(2));
        assert_eq!(doc.get(0, 15), Ink::Level(2).rgba());
        assert_eq!(doc.get(15, 0), Ink::Clear.rgba());
        let mut doc = self::doc();
        doc.rectangle((2, 2), (5, 6), ink);
        assert_eq!(doc.get(2, 6), ink.rgba());
        assert_eq!(doc.get(3, 3), Ink::Clear.rgba());
        assert!(!doc.paint(16, 0, ink));
    }

    #[test]
    fn fills_stay_in_their_frame_and_frames_come_and_go() {
        let mut doc = doc();
        assert!(doc.duplicate_frame(0));
        assert_eq!((doc.frames(), doc.height), (2, 32));
        doc.fill(3, 3, Ink::Level(4));
        assert_eq!(doc.get(0, 15), Ink::Level(4).rgba());
        assert_eq!(doc.get(0, 16), Ink::Clear.rgba());
        assert!(doc.remove_frame(0));
        assert_eq!(doc.get(0, 0), Ink::Clear.rgba());
        assert!(!doc.remove_frame(0));
    }

    #[test]
    fn undo_and_redo_whole_steps() {
        let mut doc = doc();
        doc.checkpoint();
        doc.paint(1, 1, Ink::Level(3));
        doc.paint(2, 2, Ink::Level(3));
        doc.checkpoint();
        doc.duplicate_frame(0);
        assert!(doc.undo());
        assert_eq!(doc.frames(), 1);
        assert!(doc.undo());
        assert_eq!(doc.get(1, 1), Ink::Clear.rgba());
        assert!(doc.redo());
        assert_eq!(doc.get(2, 2), Ink::Level(3).rgba());
    }

    /// A step that changed nothing isn't kept, so undo always undoes
    /// something.
    #[test]
    fn steps_that_change_nothing_leave_no_undo() {
        let mut doc = doc();
        doc.checkpoint();
        doc.paint(1, 1, Ink::Clear);
        assert!(!doc.keep_checkpoint());
        assert!(!doc.can_undo());
        doc.checkpoint();
        doc.paint(1, 1, Ink::Level(2));
        assert!(doc.keep_checkpoint());
        assert!(doc.undo());
        assert_eq!(doc.get(1, 1), Ink::Clear.rgba());
    }
}
