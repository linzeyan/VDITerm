use std::collections::HashMap;
use std::num::NonZeroU32;
use std::ops::Range;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::index::Point;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use harfrust::{Buffer, ShapeOptions, ShaperFont, shape};
use softbuffer::Rect;
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;
use swash::{CacheKey, FontRef, tag_from_bytes};
use unicode_width::UnicodeWidthChar;

use crate::emoji;
use crate::fonts::{self, Font};
use crate::history::Rows;
use crate::panes::Area;
use crate::selection::Selection;
use crate::settings::Settings;

const SELECTION: u32 = 0x264f78;
const FOUND: u32 = 0xea5c00;

#[derive(Debug, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    pub background: u32,
    foreground: u32,
    ansi: [u32; 16],
}

/// The same colours as the schemes with these names in Windows Terminal.
pub static THEMES: [Theme; 4] = [
    Theme {
        name: "Dark+",
        background: 0x1e1e1e,
        foreground: 0xcccccc,
        ansi: [
            0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666, 0xf14c4c,
            0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5,
        ],
    },
    Theme {
        name: "Tango Dark",
        background: 0x000000,
        foreground: 0xd3d7cf,
        ansi: [
            0x000000, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753, 0xef2929,
            0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
        ],
    },
    Theme {
        name: "Campbell",
        background: 0x0c0c0c,
        foreground: 0xcccccc,
        ansi: [
            0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x0037da, 0x881798, 0x3a96dd, 0xcccccc, 0x767676, 0xe74856,
            0x16c60c, 0xf9f1a5, 0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
        ],
    },
    Theme {
        name: "One Half Dark",
        background: 0x282c34,
        foreground: 0xdcdfe4,
        ansi: [
            0x282c34, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xdcdfe4, 0x5a6374, 0xe06c75,
            0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xdcdfe4,
        ],
    },
];

impl Theme {
    /// The background with some white in it, out of 255.
    pub fn lighter(&self, white: u32) -> u32 {
        mix(self.background, 0xffffff, white)
    }

    /// Colour a program sees when it asks, or draws with, palette slot `index`.
    pub fn color(&self, index: usize, overrides: &Colors) -> Rgb {
        if let Some(rgb) = overrides[index] {
            return rgb;
        }
        let hex = match index {
            0..16 => self.ansi[index],
            16..232 => {
                let level = |n: usize| if n == 0 { 0 } else { 55 + 40 * n as u32 };
                let i = index - 16;
                level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6)
            }
            232..256 => (8 + 10 * (index as u32 - 232)) * 0x010101,
            i if i == NamedColor::Background as usize => self.background,
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                mix(0, self.ansi[i - NamedColor::DimBlack as usize], 170)
            }
            i if i == NamedColor::DimForeground as usize => mix(0, self.foreground, 170),
            _ => self.foreground,
        };
        Rgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
    }

    fn resolve(&self, color: Color, overrides: &Colors) -> u32 {
        let rgb = match color {
            Color::Spec(rgb) => rgb,
            Color::Indexed(i) => self.color(i as usize, overrides),
            Color::Named(name) => self.color(name as usize, overrides),
        };
        (rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32
    }

    fn blank(&self) -> Drawn {
        Drawn { c: ' ', fg: self.foreground, bg: self.background, style: 0 }
    }
}

const BOLD: u8 = 1;
const UNDERLINE: u8 = 1 << 1;
const STRIKE: u8 = 1 << 2;
const WIDE: u8 = 1 << 3;
const BEAM: u8 = 1 << 4;
const UNDER_CURSOR: u8 = 1 << 5;
const HOLLOW: u8 = 1 << 6;
const SPACER: char = '\0';

#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    c: char,
    fg: u32,
    bg: u32,
    style: u8,
}

pub fn mix(bg: u32, fg: u32, alpha: u32) -> u32 {
    let a = alpha + (alpha >> 7);
    let blend = |mask: u32| (((fg & mask) * a + (bg & mask) * (256 - a)) >> 8) & mask;
    blend(0xff00ff) | blend(0x00ff00)
}

struct Face {
    font: Font,
    key: CacheKey,
    /// Bold text in a font that has no bold: thicken the regular letters.
    thicken: bool,
}

impl Face {
    fn open(family: &str, bold: bool) -> Option<Self> {
        let font = fonts::open(family, bold)?;
        let key = FontRef::from_offset(font.data(), font.offset)?.key;
        Some(Self { font, key, thicken: false })
    }

    fn font(&self) -> FontRef<'_> {
        FontRef { data: self.font.data(), offset: self.font.offset, key: self.key }
    }

    /// The regular and bold fonts of a family, if it can be used for the main text.
    fn pair(family: &str) -> Option<[Self; 2]> {
        let (regular, mut bold) = (Self::open(family, false)?, Self::open(family, true)?);
        if regular.font.same_file(&bold.font) {
            let weights = tag_from_bytes(b"wght");
            bold.thicken =
                regular.font.offset == bold.font.offset && regular.font().variations().all(|v| v.tag() != weights);
        }
        (regular.advance('M') > 0.0).then_some([regular, bold])
    }

    /// Width of a character at size 1.
    fn advance(&self, c: char) -> f32 {
        self.font().glyph_metrics(&[]).scale(1.0).advance_width(self.font().charmap().map(c))
    }
}

enum Glyph {
    /// How much of the text colour each pixel gets.
    Mask(Vec<u8>),
    /// Red, green, blue and opacity, the colours already multiplied by the opacity.
    Color(Vec<[u8; 4]>),
}

/// Where a pane is in the window, and what is painted there now.
#[derive(Default)]
pub struct View {
    pub frame: Area,
    pub border: u32,
    /// The frame without its border.
    pub inside: Area,
    pub area: Area,
    /// The strip at the right for the scroll bar.
    pub bar: Area,
    /// Shown where the cursor is until the program starts.
    pub note: Option<String>,
    /// The link the pointer is on.
    pub link: Option<Range<usize>>,
    /// The first row to show. None to follow the program.
    pub top: Option<usize>,
    pub selection: Option<Selection>,
    /// All places on the screen with what the user is looking for.
    pub matches: Vec<Range<usize>>,
    shown: Vec<Drawn>,
    /// Where the scroll bar is, and how high.
    pub thumb: Option<(usize, usize)>,
}

impl View {
    /// Forget what is on screen, so the next draw paints everything.
    pub fn reset(&mut self) {
        self.shown.clear();
    }

    pub fn top<T>(&self, rows: &Rows<T>) -> usize {
        self.top.map_or(rows.screen(), |top| top.clamp(rows.first(), rows.screen()))
    }

    pub fn scroll_to<T>(&mut self, rows: &Rows<T>, top: usize) {
        self.top = (top < rows.screen()).then(|| top.max(rows.first()));
    }

    /// The place in `rows` of a cell of the pane.
    pub fn place<T>(&self, rows: &Rows<T>, at: Point<usize>) -> usize {
        (self.top(rows) + at.line) * rows.columns() + at.column.0
    }

    /// Drop the selection if its text is gone.
    fn check_selection<T>(&mut self, rows: &Rows<T>) {
        let columns = rows.columns();
        self.selection.take_if(|selection| {
            let Range { start, end } = selection.range;
            let on_screen = start < end && end > rows.screen() * columns;
            start < rows.first() * columns || on_screen && rows.term.selection.is_none()
        });
    }
}

/// Where the scroll bar is in a strip of this height, and how high. None if there is nothing to scroll.
pub fn thumb(strip: Area, history: usize, offset: usize, lines: usize) -> Option<(usize, usize)> {
    let height = (strip.h * lines / (history + lines).max(1)).max(3 * strip.w).min(strip.h);
    let top = ((strip.h - height) as f64 * (history - offset) as f64 / history as f64) as usize;
    (history > 0).then_some((top, height))
}

/// How far to scroll back to get the top of the scroll bar `top` pixels down its strip.
pub fn offset_at(strip: Area, history: usize, lines: usize, top: f64) -> usize {
    let height = thumb(strip, history, 0, lines).map_or(0, |(_, height)| height);
    let share = (top / (strip.h - height).max(1) as f64).clamp(0.0, 1.0);
    history - (share * history as f64).round() as usize
}

pub struct Screen {
    /// The font family in use.
    pub family: String,
    /// Regular, bold, then the fonts for characters those do not have.
    faces: Vec<Face>,
    unopened: Vec<&'static str>,
    emoji: Option<Face>,
    scaler: ScaleContext,
    glyphs: HashMap<(char, u8), Glyph>,
    theme: &'static Theme,
    size: f32,
    baseline: i32,
    /// The size of a cell without the space that the user added, and how much of that is at the left and above.
    natural: (usize, usize),
    space: (i32, i32),
    pub cell_w: usize,
    pub cell_h: usize,
    next: Vec<Drawn>,
}

impl Screen {
    pub fn new(scale: f64, settings: &Settings) -> Result<Self, String> {
        let family = fonts::default_family();
        let faces = Face::pair(&family).ok_or_else(|| format!("無法使用字型 {family}"))?;
        let mut screen = Self {
            family,
            faces: faces.into(),
            unopened: vec!["Malgun Gothic", "Microsoft JhengHei", "Segoe UI Symbol"],
            emoji: Face::open("Segoe UI Emoji", false),
            scaler: ScaleContext::new(),
            glyphs: HashMap::new(),
            theme: settings.theme,
            size: 0.0,
            baseline: 0,
            natural: (0, 0),
            space: (0, 0),
            cell_w: 0,
            cell_h: 0,
            next: Vec::new(),
        };
        screen.apply(scale, settings);
        Ok(screen)
    }

    pub fn font(&self) -> Font {
        self.faces[0].font.clone()
    }

    pub fn apply(&mut self, scale: f64, settings: &Settings) {
        let chosen = fonts::exists(&settings.font).then(|| settings.font.clone());
        let family = chosen.unwrap_or_else(fonts::default_family);
        if family != self.family
            && let Some(faces) = Face::pair(&family)
        {
            self.faces.splice(..2, faces);
            self.family = family;
        }
        self.theme = settings.theme;
        let width = (settings.cell as f64 * scale).round().max(4.0) as usize;
        self.size = width as f32 / self.faces[0].advance('M');
        let metrics = self.faces[0].font().metrics(&[]).scale(self.size);
        let height = (metrics.ascent + metrics.descent.abs() + metrics.leading).ceil() as usize;
        self.natural = (width, height);
        self.cell_w = width + (settings.letter_spacing as f64 * scale).round() as usize;
        self.cell_h = (height * settings.line_height as usize).div_ceil(100);
        self.space = ((self.cell_w - width) as i32 / 2, (self.cell_h as i32 - height as i32).div_euclid(2));
        self.baseline = self.space.1 + (metrics.ascent + metrics.leading).round() as i32;
        self.glyphs.clear();
    }

    /// The font for a character: the main one, or the first other one that has it, opened when first needed.
    fn face(&mut self, c: char, bold: usize) -> (usize, u16) {
        let mut candidates = [bold].into_iter().chain(2..);
        loop {
            let index = candidates.next().expect("endless");
            if index == self.faces.len() {
                let Some(family) = self.unopened.pop() else { return (bold, 0) };
                match Face::open(family, false) {
                    Some(face) => self.faces.push(face),
                    None => return self.face(c, bold),
                }
            }
            let id = self.faces[index].font().charmap().map(c);
            if id != 0 {
                return (index, id);
            }
        }
    }

    fn rasterize(&mut self, c: char, style: u8) -> Glyph {
        let wide = style & WIDE != 0;
        let text = emoji::split(c.encode_utf8(&mut [0; 4]));
        if wide && let Some(glyph) = self.rasterize_emoji(&text) {
            return glyph;
        }
        let c = text.chars().next().unwrap_or(' ');
        let width = self.cell_w * if wide { 2 } else { 1 };
        if let Some(image) = block(c, (width, self.cell_h)) {
            return Glyph::Mask(image);
        }
        let (index, id) = self.face(c, (style & BOLD) as usize);
        let face = &self.faces[index];
        // Of the fonts for missing characters, only the regular ones are opened.
        let thicken = face.thicken || index > 1 && style & BOLD != 0;
        let font = face.font();
        let advance = font.glyph_metrics(&[]).scale(self.size).advance_width(id);
        let shrink = shrink(advance, width);
        let scaler = self.scaler.builder(font).size(self.size * shrink).hint(true);
        let mut scaler = scaler.variations([("wght", face.font.weight)]).build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .embolden(if thicken { self.size / 48.0 } else { 0.0 })
            .render(&mut scaler, id);
        let image = image.unwrap_or_default();
        let at = image.placement;
        let left = |width: usize| at.left + ((width as f32 - advance * shrink) / 2.0).round() as i32;
        let top = self.baseline - at.top;
        // Lines and arrows that touch those in the next cell.
        if !wide && matches!(c, '\u{2500}'..='\u{257f}' | '\u{e0b0}'..='\u{e0bf}') {
            let (left, top) = (left(self.natural.0), top - self.space.1);
            let image = place(&image.data, at.width as usize, (left, top), self.natural);
            let rows = touching(top..top + at.height as i32, self.natural.1);
            return Glyph::Mask(extend(&image, self.natural.0, rows, self.space, (width, self.cell_h)));
        }
        Glyph::Mask(place(&image.data, at.width as usize, (left(width), top), (width, self.cell_h)))
    }

    /// Two cells with an emoji, which may be made of several characters and drawn as several pictures.
    fn rasterize_emoji(&mut self, text: &str) -> Option<Glyph> {
        let face = self.emoji.as_ref()?;
        let font = face.font();
        text.chars().next().filter(|&c| font.charmap().map(c) != 0)?;
        let mut shaped = Buffer::new();
        shaped.push_str(text);
        shaped.guess_segment_properties();
        let shaper = harfrust::Font::new(face.font.shared(), face.font.index())?;
        shape(&ShaperFont::new(&shaper), &mut shaped, ShapeOptions::new()).ok()?;
        let unit = self.size / shaper.units_per_em() as f32;
        let (mut glyphs, mut advance) = (Vec::new(), 0.0);
        for (glyph, at) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            glyphs.push((glyph.glyph_id as u16, advance + at.x_offset as f32 * unit, at.y_offset as f32 * unit));
            advance += at.x_advance as f32 * unit;
        }
        let size = (2 * self.cell_w, self.cell_h);
        let shrink = shrink(advance, size.0);
        let start = (size.0 as f32 - advance * shrink) / 2.0;
        let scaler = self.scaler.builder(font).size(self.size * shrink).hint(true);
        let mut scaler = scaler.variations([("wght", face.font.weight)]).build();
        let (mut cell, mut colored) = (vec![[0; 4]; size.0 * size.1], false);
        for (id, x, y) in glyphs {
            let image = Render::new(&[Source::ColorOutline(0), Source::Outline])
                .format(Format::Alpha)
                .render(&mut scaler, id)
                .unwrap_or_default();
            let picture = match image.content {
                Content::Color => image.data.as_chunks().0.to_vec(),
                _ => image.data.iter().map(|&alpha| [alpha; 4]).collect(),
            };
            colored |= image.content == Content::Color;
            let at = image.placement;
            let left = at.left + (start + x * shrink).round() as i32;
            let top = self.baseline - at.top - (y * shrink).round() as i32;
            for (under, over) in cell.iter_mut().zip(place(&picture, at.width as usize, (left, top), size)) {
                let through = 255 - over[3] as u32;
                *under = std::array::from_fn(|i| over[i].saturating_add((under[i] as u32 * through / 255) as u8));
            }
        }
        Some(if colored { Glyph::Color(cell) } else { Glyph::Mask(cell.iter().map(|pixel| pixel[3]).collect()) })
    }

    fn paint(&mut self, cell: Drawn, x: usize, y: usize, pixels: &mut [u32], stride: usize) {
        let key = (cell.c, cell.style & (BOLD | WIDE));
        if !self.glyphs.contains_key(&key) {
            let glyph = self.rasterize(cell.c, key.1);
            self.glyphs.insert(key, glyph);
        }
        let glyph = &self.glyphs[&key];
        let width = self.cell_w * if cell.style & WIDE != 0 { 2 } else { 1 };
        let line = (self.cell_h / 16).max(1);
        for row in 0..self.cell_h {
            let start = (y + row) * stride + x;
            let target = &mut pixels[start..start + width];
            match glyph {
                Glyph::Mask(mask) => {
                    for (pixel, &alpha) in target.iter_mut().zip(&mask[row * width..]) {
                        *pixel = match alpha {
                            0 => cell.bg,
                            255 => cell.fg,
                            a => mix(cell.bg, cell.fg, a as u32),
                        };
                    }
                }
                Glyph::Color(colors) => {
                    for (pixel, &[r, g, b, a]) in target.iter_mut().zip(&colors[row * width..]) {
                        *pixel = mix(cell.bg, 0, a as u32) + u32::from_be_bytes([0, r, g, b]);
                    }
                }
            }
            let below = |top: usize| (top..top + line).contains(&row);
            let edge = row < line || row >= self.cell_h - line;
            if cell.style & UNDERLINE != 0 && below(self.baseline as usize + line)
                || cell.style & STRIKE != 0 && below((self.space.1 + (self.baseline - self.space.1) * 2 / 3) as usize)
                || cell.style & UNDER_CURSOR != 0 && row >= self.cell_h - 2 * line
                || cell.style & HOLLOW != 0 && edge
            {
                target.fill(cell.fg);
            } else if cell.style & HOLLOW != 0 {
                target[..line].fill(cell.fg);
                target[width - line..].fill(cell.fg);
            } else if cell.style & BEAM != 0 {
                target[..2 * line].fill(cell.fg);
            }
        }
    }

    fn collect<T: EventListener>(
        &mut self,
        rows: &Rows<T>,
        view: &View,
        preedit: &str,
        focused: bool,
    ) -> (usize, usize) {
        let (cols, lines, top) = (rows.columns(), rows.end() - rows.screen(), view.top(rows));
        let content = rows.term.renderable_content();
        self.next.clear();
        self.next.resize(cols * lines, self.theme.blank());
        let selection = view.selection.as_ref().map_or(0..0, |selection| selection.range.clone());
        let mut matches = view.matches.iter().peekable();
        let found = mix(self.theme.background, FOUND, 85);

        for row in 0..lines {
            for (col, item) in rows.cells(top + row).iter().enumerate() {
                let at = (top + row) * cols + col;
                let flags = item.flags;
                let bright = match item.fg {
                    Color::Named(name) if flags.contains(Flags::BOLD) && (name as usize) < 8 => {
                        Color::Named(name.to_bright())
                    }
                    other => other,
                };
                let mut fg = self.theme.resolve(bright, content.colors);
                let mut bg = self.theme.resolve(item.bg, content.colors);
                if flags.contains(Flags::DIM) {
                    fg = mix(bg, fg, 170);
                }
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                while matches.next_if(|range| range.end <= at).is_some() {}
                if selection.contains(&at) {
                    bg = SELECTION;
                } else if matches.peek().is_some_and(|range| range.contains(&at)) {
                    bg = found;
                }
                let c = if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    SPACER
                } else if flags.contains(Flags::HIDDEN) || item.c.is_control() {
                    ' '
                } else {
                    item.c
                };
                let bit = |flag: Flags, style: u8| if flags.intersects(flag) { style } else { 0 };
                let style = bit(Flags::BOLD, BOLD)
                    | bit(Flags::ALL_UNDERLINES, UNDERLINE)
                    | bit(Flags::STRIKEOUT, STRIKE)
                    | bit(Flags::WIDE_CHAR, WIDE);
                let linked = view.link.as_ref().is_some_and(|link| link.contains(&at));
                let style = if linked { style | UNDERLINE } else { style };
                self.next[row * cols + col] = Drawn { c, fg, bg, style };
            }
        }

        let cursor = content.cursor;
        let (line, column) = (rows.screen() - top + cursor.point.line.0 as usize, cursor.point.column.0);
        if line >= lines {
            return (0, 0);
        }
        let start = line * cols + column;
        let cell = &mut self.next[start];
        match cursor.shape {
            CursorShape::Hidden => {}
            CursorShape::Block if focused => std::mem::swap(&mut cell.fg, &mut cell.bg),
            CursorShape::Beam if focused => cell.style |= BEAM,
            CursorShape::Underline if focused => cell.style |= UNDER_CURSOR,
            _ => cell.style |= HOLLOW,
        }

        let mut col = column;
        let note = view.note.as_deref().unwrap_or_default();
        let muted = mix(self.theme.background, self.theme.foreground, 170);
        let texts = [(preedit, UNDERLINE, 0xffffff), (note, 0, muted)];
        for (c, mark, fg) in texts.into_iter().flat_map(|(text, mark, fg)| text.chars().map(move |c| (c, mark, fg))) {
            let width = c.width().unwrap_or(0);
            if width == 0 || col + width > cols {
                continue;
            }
            let style = mark | if width == 2 { WIDE } else { 0 };
            let cell = Drawn { c, fg, style, ..self.theme.blank() };
            self.next[line * cols + col] = cell;
            if width == 2 {
                self.next[line * cols + col + 1] = Drawn { c: SPACER, ..cell };
            }
            col += width;
        }
        (column, line)
    }

    /// Paint the cells that differ from the last call. Returns where the cursor is, and the painted areas.
    pub fn draw<T: EventListener>(
        &mut self,
        rows: &Rows<T>,
        view: &mut View,
        preedit: &str,
        focused: bool,
        pixels: &mut [u32],
        stride: usize,
    ) -> (Area, Vec<Rect>) {
        view.check_selection(rows);
        let cols = rows.columns();
        let area = view.area;
        let mut damage = Vec::new();
        let cursor = self.collect(rows, view, preedit, focused);
        let whole = view.shown.len() != self.next.len();
        if whole {
            view.shown = vec![self.theme.blank(); self.next.len()];
            fill(pixels, stride, view.frame, view.border);
            fill(pixels, stride, view.inside, self.theme.background);
            damage.extend(rect(view.frame));
            view.thumb = None;
        }
        let (first, screen) = (rows.first(), rows.screen());
        let bar = thumb(view.bar, screen - first, screen - view.top(rows), rows.end() - screen);
        if bar != view.thumb {
            view.thumb = bar;
            fill(pixels, stride, view.bar, self.theme.background);
            if let Some((top, h)) = bar {
                let edge = view.bar.w / 5;
                let thumb = Area { x: view.bar.x + edge, y: view.bar.y + top, w: view.bar.w - 2 * edge, h };
                fill(pixels, stride, thumb, self.theme.lighter(80));
            }
            damage.extend(rect(view.bar));
        }
        let (cell_w, cell_h) = (self.cell_w, self.cell_h);
        let place = |col: usize, row: usize, cells: usize| Area {
            x: area.x + col * cell_w,
            y: area.y + row * cell_h,
            w: cells * cell_w,
            h: cell_h,
        };
        for row in 0..self.next.len() / cols {
            let mut changed: Option<(usize, usize)> = None;
            for col in 0..cols {
                let i = row * cols + col;
                let mut cell = self.next[i];
                if cell == view.shown[i] {
                    continue;
                }
                view.shown[i] = cell;
                let last = if cell.style & WIDE != 0 { col + 1 } else { col };
                changed = Some((changed.map_or(col, |c| c.0), last));
                if cell.c == SPACER {
                    if col > 0 && self.next[i - 1].style & WIDE != 0 {
                        continue;
                    }
                    cell.c = ' ';
                }
                if last == cols {
                    cell.style &= !WIDE;
                }
                let at = place(col, row, if cell.style & WIDE != 0 { 2 } else { 1 });
                // A window can be smaller than the smallest terminal.
                if at.x + at.w <= area.x + area.w && at.y + at.h <= area.y + area.h {
                    self.paint(cell, at.x, at.y, pixels, stride);
                }
            }
            if let Some((first, last)) = changed.filter(|_| !whole) {
                damage.extend(rect(place(first, row, last.min(cols - 1) + 1 - first)));
            }
        }
        (place(cursor.0, cursor.1, 1), damage)
    }
}

/// How much smaller to draw something so that it fits, or 1.
fn shrink(advance: f32, width: usize) -> f32 {
    let shrink = (width as f32 / advance.max(1.0)).min(1.0);
    if shrink > 0.98 { 1.0 } else { shrink }
}

/// The block characters, which fonts draw with soft edges that show as lines between the cells.
fn block(c: char, (w, h): (usize, usize)) -> Option<Vec<u8>> {
    // Which quarters are filled: upper left 1, upper right 2, lower left 4, lower right 8.
    const QUARTERS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
    let n = (c as usize).checked_sub(0x2580).filter(|&n| n < 0x20)?;
    let eighths = |size: usize, eighths: usize| (size * eighths + 4) / 8;
    let pixel = |i: usize| {
        let (x, y) = (i % w, i / w);
        let filled = match n {
            0x00 => y < eighths(h, 4),
            0x01..=0x08 => y >= eighths(h, 8 - n),
            0x09..=0x0f => x < eighths(w, 16 - n),
            0x10 => x >= eighths(w, 4),
            0x11..=0x13 => return [64, 128, 191][n - 0x11],
            0x14 => y < eighths(h, 1),
            0x15 => x >= eighths(w, 7),
            _ => {
                let quarter = usize::from(x >= eighths(w, 4)) + 2 * usize::from(y >= eighths(h, 4));
                QUARTERS[n - 0x16] >> quarter & 1 == 1
            }
        };
        if filled { 255 } else { 0 }
    };
    Some((0..w * h).map(pixel).collect())
}

/// The rows of a cell to repeat its edges from. Rounding can leave one empty row between a line and the next cell.
fn touching(glyph: Range<i32>, height: usize) -> Range<i32> {
    let height = height as i32;
    let start = if glyph.start == 1 { 1 } else { 0 };
    start..if glyph.end == height - 1 { glyph.end } else { height }
}

/// Make the picture of a cell larger by repeating its edges, or smaller by cutting them off.
fn extend(image: &[u8], w: usize, rows: Range<i32>, (left, top): (i32, i32), size: (usize, usize)) -> Vec<u8> {
    let nearest =
        |at: usize, space: i32, edge: &Range<i32>| (at as i32 - space).clamp(edge.start, edge.end - 1) as usize;
    let pixel = |i: usize| image[nearest(i / size.0, top, &rows) * w + nearest(i % size.0, left, &(0..w as i32))];
    (0..size.0 * size.1).map(pixel).collect()
}

/// Copy a glyph image into an empty cell of `size`, leaving out what does not fit.
fn place<T: Copy + Default>(image: &[T], width: usize, (left, top): (i32, i32), size: (usize, usize)) -> Vec<T> {
    let mut cell = vec![T::default(); size.0 * size.1];
    for (i, &value) in image.iter().enumerate() {
        let (x, y) = (left + (i % width) as i32, top + (i / width) as i32);
        if (0..size.0 as i32).contains(&x) && (0..size.1 as i32).contains(&y) {
            cell[y as usize * size.0 + x as usize] = value;
        }
    }
    cell
}

fn fill(pixels: &mut [u32], stride: usize, area: Area, color: u32) {
    for row in pixels.chunks_mut(stride).skip(area.y).take(area.h) {
        row[area.x..area.x + area.w].fill(color);
    }
}

pub fn rect(area: Area) -> Option<Rect> {
    Some(Rect {
        x: area.x as u32,
        y: area.y as u32,
        width: NonZeroU32::new(area.w as u32)?,
        height: NonZeroU32::new(area.h as u32)?,
    })
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::index::Side;

    use super::*;
    use crate::history::tests::Rig as Terminal;
    use crate::selection::Kind;

    struct Rig {
        screen: Screen,
        view: View,
        terminal: Terminal,
        pixels: Vec<u32>,
        stride: usize,
    }

    impl Rig {
        fn new() -> Self {
            let screen = Screen::new(1.0, &Settings::default()).unwrap();
            let stride = 20 * screen.cell_w;
            let pixels = vec![0; stride * 5 * screen.cell_h];
            let area = Area { x: 0, y: 0, w: stride, h: 5 * screen.cell_h };
            let view = View { frame: area, inside: area, area, ..Default::default() };
            Self { screen, view, terminal: Terminal::new(20, 5, 10_000), pixels, stride }
        }

        /// Feeds program output and returns the changed areas in cells: (column, row, width).
        fn feed(&mut self, text: &str) -> Vec<(usize, usize, usize)> {
            self.terminal.feed(&emoji::join(text));
            let rows = self.terminal.rows();
            let (_, damage) = self.screen.draw(&rows, &mut self.view, "", true, &mut self.pixels, self.stride);
            let (w, h) = (self.screen.cell_w, self.screen.cell_h);
            damage.iter().map(|r| (r.x as usize / w, r.y as usize / h, r.width.get() as usize / w)).collect()
        }
    }

    #[test]
    fn typing_repaints_only_the_new_letter_and_the_cursor() {
        let mut rig = Rig::new();
        rig.feed("hello\r\nworld");
        assert_eq!(rig.feed("x"), [(5, 1, 2)]);
        assert_eq!(rig.feed(""), []);
    }

    #[test]
    fn partial_repaints_match_a_full_repaint() {
        let mut rig = Rig::new();
        for text in [
            "中文 abc",
            "\r\x1b[31mab",
            "\x1b[1;2Hx",
            "\x1b[7m中\x1b[0m",
            "\r\n\x1b[4m底線\x1b[0m",
            "\x1b[H\x1b[2K",
            "\r\n\n\n\n\n中",
        ] {
            rig.feed(text);
            let partial = rig.pixels.clone();
            rig.view.reset();
            rig.pixels.fill(1);
            assert_eq!(rig.feed(""), [(0, 0, 20)], "the whole pane is shown once");
            assert!(partial == rig.pixels, "stale pixels after {text:?}");
        }
    }

    #[test]
    fn a_selection_that_is_still_empty_survives_a_repaint() {
        let mut rig = Rig::new();
        rig.feed("hello");
        rig.view.selection = Some(Selection::new(&rig.terminal.rows(), Kind::Cells, 1, Side::Left));
        rig.feed("");
        assert!(rig.view.selection.is_some());
    }

    #[test]
    fn a_pane_never_paints_outside_its_frame() {
        let mut rig = Rig::new();
        rig.pixels.fill(0x123456);
        let (w, h) = (rig.screen.cell_w, rig.screen.cell_h);
        rig.view.frame = Area { x: w, y: h, w: 3 * w, h: 2 * h };
        rig.view.inside = rig.view.frame.inside(2);
        rig.view.area = rig.view.inside;
        rig.feed("中文中文中文\r\n中文中文中文\r\n中文");
        for (i, &pixel) in rig.pixels.iter().enumerate() {
            let inside = rig.view.frame.contains((i % rig.stride) as f64, (i / rig.stride) as f64);
            assert!(inside || pixel == 0x123456, "painted at {i}");
        }
    }

    #[test]
    fn the_space_around_the_text_has_the_colour_of_the_background() {
        let mut rig = Rig::new();
        let w = rig.screen.cell_w;
        rig.pixels.fill(0x123456);
        rig.view.area = rig.view.inside.inside(w);
        rig.feed("\x1b[41mabc");
        let edge = |i: usize| !rig.view.area.contains((i % rig.stride) as f64, (i / rig.stride) as f64);
        let background = rig.screen.theme.background;
        assert!(rig.pixels.iter().enumerate().all(|(i, &pixel)| !edge(i) || pixel == background));
        assert!(rig.pixels[w * rig.stride + w] != background, "the text is painted beside it");
    }

    #[test]
    fn matches_are_marked_until_the_search_ends() {
        let mut rig = Rig::new();
        rig.feed("\x1b[?25lerr x err\r\nerr");
        let plain = rig.pixels.clone();
        rig.view.matches = vec![0..3, 6..9, 20..23];
        assert_eq!(rig.feed(""), [(0, 0, 9), (0, 1, 3)]);
        rig.view.matches.clear();
        rig.feed("");
        assert!(rig.pixels == plain);
    }

    #[test]
    fn the_scroll_bar_and_the_place_it_is_dragged_to_agree() {
        let strip = Area { x: 0, y: 0, w: 10, h: 1000 };
        assert_eq!(thumb(strip, 0, 0, 50), None);
        assert_eq!(thumb(strip, 50, 0, 50), Some((500, 500)));
        assert_eq!(thumb(strip, 50, 50, 50), Some((0, 500)));
        assert_eq!(thumb(strip, 100_000, 0, 50), Some((970, 30)));
        for (history, step) in [(50, 1), (100_000, 104)] {
            for offset in [0, history / 3, history] {
                let (top, _) = thumb(strip, history, offset, 50).unwrap();
                assert!(offset_at(strip, history, 50, top as f64).abs_diff(offset) <= step, "{history} {offset}");
            }
            assert_eq!(offset_at(strip, history, 50, -5.0), history);
            assert_eq!(offset_at(strip, history, 50, 5000.0), 0);
        }
    }

    #[test]
    fn a_link_and_a_note_are_painted_and_leave_nothing_behind() {
        let mut rig = Rig::new();
        rig.feed("\x1b[?25lab https://a.b/c x");
        let plain = rig.pixels.clone();
        rig.view.link = Some(3..16);
        assert_eq!(rig.feed(""), [(3, 0, 13)]);
        rig.view.link = None;
        rig.view.note = Some("正在啟動 WSL…".into());
        rig.feed("");
        assert!(rig.pixels != plain);
        rig.view.note = None;
        rig.feed("");
        assert!(rig.pixels == plain);
    }

    #[cfg(windows)]
    #[test]
    fn emoji_are_in_colour_and_symbols_follow_the_text_colour() {
        let is_grey = |p: &u32| (p >> 16) & 0xff == (p >> 8) & 0xff && (p >> 8) & 0xff == p & 0xff;
        let mut rig = Rig::new();
        rig.feed("\x1b[?25l✓ ★");
        assert!(rig.pixels.iter().all(is_grey));
        rig.feed("😀");
        let colored = rig.pixels.iter().filter(|p| !is_grey(p)).count();
        assert!(colored > rig.screen.cell_w * rig.screen.cell_h / 2, "{colored} coloured pixels");
    }

    #[cfg(windows)]
    #[test]
    fn combined_emoji_are_drawn_whole_in_two_cells() {
        let mut rig = Rig::new();
        let mut draw = |text: &str| {
            rig.feed(&format!("\x1b[?25l\x1b[H\x1b[2J{text}"));
            assert_eq!(rig.terminal.term.grid().cursor.point.column.0, 2, "{text}");
            rig.pixels.clone()
        };
        let families = [draw("👨‍👩‍👧"), draw("👨‍👩‍👦"), draw("👨")];
        assert!(families[0] != families[1] && families[0] != families[2], "someone is missing");
        assert!(draw("👍🏽") != draw("👍🏿"));
        assert!(draw("🇹🇼") != draw("🇹🇭"));
        for whole in ["❤️", "👩‍💻", "🏳️‍🌈", "1️⃣", "#️⃣"] {
            let blue = |p: &u32| p & 0xff;
            let red = |p: &u32| p >> 16 & 0xff;
            assert!(draw(whole).iter().any(|p| blue(p).abs_diff(red(p)) > 60), "{whole} has no colour");
        }
    }

    #[test]
    fn more_space_moves_letters_apart_and_keeps_lines_joined() {
        let draw = |text: &str, line_height, letter_spacing| {
            let mut rig = Rig::new();
            rig.screen.apply(1.0, &Settings { line_height, letter_spacing, ..Settings::default() });
            let (w, h) = (rig.screen.cell_w, rig.screen.cell_h);
            (rig.stride, rig.pixels) = (20 * w, vec![0; 20 * w * 5 * h]);
            rig.view.area = Area { x: 0, y: 0, w: 20 * w, h: 5 * h };
            (rig.view.frame, rig.view.inside) = (rig.view.area, rig.view.area);
            rig.feed(&format!("\x1b[?25l{text}"));
            let background = rig.screen.theme.background;
            let lit = rig.pixels.iter().map(|&pixel| pixel != background).collect::<Vec<_>>();
            (lit, rig.stride, h)
        };
        let count = |(lit, ..): (Vec<bool>, usize, usize)| lit.into_iter().filter(|&lit| lit).count();
        assert_eq!(count(draw("abg 中", 100, 0)), count(draw("abg 中", 150, 3)), "the letters stay the same");
        for (line_height, letter_spacing) in [(100, 0), (150, 3), (200, 8), (80, 0)] {
            let (lit, stride, h) = draw("█│\r\n█│\r\n───", line_height, letter_spacing);
            let w = stride / 20;
            assert!((0..2 * h).all(|y| lit[y * stride..][..w].iter().all(|&lit| lit)), "{line_height}: a gap in █");
            assert!((0..2 * h).all(|y| lit[y * stride + w..][..w].contains(&true)), "{line_height}: a gap in │");
            let gap = (0..3 * w).find(|x| (2 * h..3 * h).all(|y| !lit[y * stride + x]));
            assert_eq!(gap, None, "{letter_spacing}: a gap in ─");
        }
    }

    #[test]
    fn blocks_that_belong_together_fill_the_cell_once() {
        for size in [(9, 18), (10, 19), (13, 25)] {
            let filled = |c| block(c, size).unwrap();
            assert!(filled('█').iter().all(|&alpha| alpha == 255));
            for (one, other) in ["▀▄", "▌▐", "▔▇", "▕▉", "▖▜", "▗▛", "▘▟", "▝▙", "▚▞"].map(|pair| {
                let mut pair = pair.chars();
                (pair.next().unwrap(), pair.next().unwrap())
            }) {
                let sum = filled(one).iter().zip(filled(other)).map(|(&a, b)| a as u32 + b as u32).collect::<Vec<_>>();
                assert!(sum.iter().all(|&sum| sum == 255), "{one}{other} {size:?}");
            }
            assert_eq!(filled('▌')[..size.0].iter().filter(|&&a| a > 0).count(), (size.0 * 4).div_ceil(8));
            assert!(filled('▘')[0] == 255 && filled('▝')[size.0 - 1] == 255 && filled('▖')[0] == 0);
        }
        assert!(block('│', (9, 18)).is_none() && block('■', (9, 18)).is_none());
    }

    #[test]
    fn a_new_theme_and_text_size_leave_nothing_of_the_old_ones() {
        let mut rig = Rig::new();
        rig.feed("\x1b[?25labc 中文");
        for theme in &THEMES {
            rig.screen.apply(1.0, &Settings { cell: 6, theme, ..Settings::default() });
            rig.view.reset();
            rig.feed("\x1b[H\x1b[2J");
            assert!(rig.pixels.iter().all(|&pixel| pixel == theme.background), "{}", theme.name);
        }
    }

    #[cfg(windows)]
    #[test]
    fn every_installed_font_shows_letters_and_a_different_bold() {
        let mut rig = Rig::new();
        for font in fonts::families() {
            rig.screen.apply(1.0, &Settings { font: font.clone(), ..Settings::default() });
            assert_eq!(rig.screen.family, font);
            let mut ink = |c| match rig.screen.rasterize('M', c) {
                Glyph::Mask(mask) => mask.iter().map(|&a| a as u32).sum::<u32>(),
                Glyph::Color(_) => 0,
            };
            let (regular, bold) = (ink(0), ink(BOLD));
            println!("{font}: {regular} {bold}");
            assert!(regular > 0 && bold > regular, "{font}");
        }
    }

    #[test]
    fn palette_matches_the_xterm_256_colour_table() {
        let none = Colors::default();
        let resolve = |color, overrides| THEMES[0].resolve(color, overrides);
        assert_eq!(resolve(Color::Indexed(16), &none), 0x000000);
        assert_eq!(resolve(Color::Indexed(196), &none), 0xff0000);
        assert_eq!(resolve(Color::Indexed(231), &none), 0xffffff);
        assert_eq!(resolve(Color::Indexed(244), &none), 0x808080);
    }
}
