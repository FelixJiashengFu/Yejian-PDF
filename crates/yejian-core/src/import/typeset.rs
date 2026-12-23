//! Sets a [`Book`] as pages of real text and vector shapes, then writes them as a PDF.
//!
//! Glyphs stay outlines and pictures keep every source pixel, so the reader's own renderer
//! decides the resolution. Search, selection, links and the outline work as in any PDF.

use std::collections::HashMap;
use std::sync::Arc;

use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::destination::XyzDestination;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::metadata::Metadata;
use krilla::outline::{Outline, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::surface::Surface;
use krilla::text::{GlyphId, KrillaGlyph};

use super::fonts::{FontBook, KAI_FACE, MONO_FACE, is_cjk, is_shared};
use super::picture::Picture;
use crate::error::{ImportErrorKind, Result, YejianError};

/// Largest side a PDF page may have in user units.
pub(super) const MAX_PAGE_PT: f32 = 14_400.0;
/// B5, the size of a Chinese trade paperback.
const PAGE: (f32, f32) = (499.0, 709.0);
const MARGIN_X: f32 = 54.0;
const MARGIN_Y: f32 = 58.0;
const BODY: f32 = 12.0;

const INK: [u8; 3] = [24, 24, 26];
const MUTED: [u8; 3] = [112, 112, 118];
const LINK: [u8; 3] = [22, 92, 122];
const RULE: [u8; 3] = [200, 200, 204];
const TINT: [u8; 3] = [243, 243, 244];

#[derive(Clone, Default, PartialEq)]
pub(super) struct Style {
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub underline: bool,
    pub strike: bool,
    /// 1: superscript, -1: subscript. A script in a superscript is 2 (low) or 3 (high), and in
    /// a subscript -2 (low) or -3 (high).
    pub script: i8,
    /// `#anchor` inside the document, or an absolute URL.
    pub link: Option<Arc<str>>,
}

pub(super) enum Piece {
    Text(String, Style),
    Picture(Picture),
    Break,
    /// A place other parts of the document can link to.
    Anchor(Arc<str>),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Default)]
pub(super) struct Para {
    pub pieces: Vec<Piece>,
    /// 1 to 6 for headings, 0 for body text.
    pub level: u8,
    pub align: Align,
    pub indent: f32,
    pub marker: Option<String>,
    pub quote: u8,
}

impl Para {
    pub fn text(text: impl Into<String>, level: u8) -> Self {
        Self {
            pieces: vec![Piece::Text(text.into(), Style::default())],
            level,
            ..Self::default()
        }
    }

    pub fn plain(&self) -> String {
        let mut out = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Text(t, _) => out.push_str(t),
                Piece::Break => out.push(' '),
                _ => {}
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub fn is_blank(&self) -> bool {
        self.pieces.iter().all(|p| match p {
            Piece::Text(t, _) => t.trim().is_empty(),
            Piece::Picture(_) => false,
            Piece::Break | Piece::Anchor(_) => true,
        })
    }
}

pub(super) struct Row {
    pub cells: Vec<Para>,
    pub header: bool,
}

pub(super) enum Block {
    Para(Para),
    Code(String),
    Picture(Picture),
    Table(Vec<Row>),
    Rule,
    PageBreak,
    Anchor(Arc<str>),
}

/// A document reduced to what the page needs.
#[derive(Default)]
pub(super) struct Book {
    pub title: Option<String>,
    pub author: Option<String>,
    pub blocks: Vec<Block>,
    /// Novel conventions: a two-character indent and no gap between Chinese paragraphs.
    pub novel: bool,
    /// Source code fills the page and has no tinted box.
    pub code_pages: bool,
    /// Let one wide table choose the page width.
    pub wide_table: bool,
    /// Author's table of contents: level, title, anchor. Headings are used without one.
    pub toc: Vec<(u8, String, Arc<str>)>,
    /// Unresolved local image references skipped during Markdown or HTML import.
    pub skipped_local_images: usize,
}

enum Draw {
    Glyphs {
        x: f32,
        y: f32,
        size: f32,
        font: usize,
        stroke: bool,
        slant: bool,
        color: [u8; 3],
        glyphs: Vec<KrillaGlyph>,
        text: String,
    },
    Picture(Picture, Rect),
    Box(Rect, [u8; 3]),
    Link(Rect, Arc<str>),
}

/// The smallest unit that a line can move: a glyph cluster or an inline picture.
struct Atom {
    width: f32,
    /// Extra space that disappears at a line end.
    gap: f32,
    run: usize,
    glyphs: std::ops::Range<usize>,
    text: std::ops::Range<usize>,
    picture: Option<usize>,
    space: bool,
    cjk: bool,
    closing: bool,
    allow: bool,
    must: bool,
}

struct Run {
    font: usize,
    size: f32,
    rise: f32,
    stroke: bool,
    slant: bool,
    style: usize,
}

struct Line {
    height: f32,
    ascent: f32,
    draws: Vec<Draw>,
    anchors: Vec<Arc<str>>,
}

const fn closes(c: char) -> bool {
    matches!(
        c,
        '，' | '。'
            | '、'
            | '；'
            | '：'
            | '？'
            | '！'
            | '」'
            | '』'
            | '）'
            | '】'
            | '》'
            | '〉'
            | '”'
            | '’'
            | '〕'
    )
}

const fn opens(c: char) -> bool {
    matches!(
        c,
        '「' | '『' | '（' | '【' | '《' | '〈' | '“' | '‘' | '〔'
    )
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
    Rect::from_xywh(x, y, w.max(0.01), h.max(0.01))
}

struct TextSpec {
    size: f32,
    leading: f32,
    width: f32,
    first: f32,
    align: Align,
    justify: bool,
    bold: bool,
    color: [u8; 3],
}

pub(super) struct Setter<'a> {
    fonts: &'a mut FontBook,
    page: (f32, f32),
    pages: Vec<Vec<Draw>>,
    y: f32,
    anchors: HashMap<Arc<str>, (usize, f32)>,
    heads: Vec<(u8, String, usize, f32)>,
    /// Where the last quotation ended, so that its bar can continue.
    quoted: (usize, f32, u8),
}

impl<'a> Setter<'a> {
    fn new(fonts: &'a mut FontBook) -> Self {
        Self {
            fonts,
            page: PAGE,
            pages: vec![Vec::new()],
            y: MARGIN_Y,
            anchors: HashMap::new(),
            heads: Vec::new(),
            quoted: (0, 0.0, 0),
        }
    }

    fn width(&self) -> f32 {
        self.page.0 - 2.0 * MARGIN_X
    }

    fn bottom(&self) -> f32 {
        self.page.1 - MARGIN_Y
    }

    fn at_top(&self) -> bool {
        self.y <= MARGIN_Y + 0.1
    }

    fn turn(&mut self) {
        self.pages.push(Vec::new());
        self.y = MARGIN_Y;
    }

    fn room(&mut self, height: f32) {
        if self.y + height > self.bottom() + 0.5 && !self.at_top() {
            self.turn();
        }
    }

    fn draw(&mut self, item: Draw) {
        if let Some(page) = self.pages.last_mut() {
            page.push(item);
        }
    }

    /// Shape a paragraph and break it into justified lines at `x = 0`.
    fn lines(&mut self, pieces: &[Piece], spec: &TextSpec) -> Vec<Line> {
        let mut text = String::new();
        let mut styles: Vec<Style> = vec![Style::default()];
        let mut spans: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
        let mut pictures: Vec<(usize, Picture)> = Vec::new();
        let mut anchors: Vec<(usize, Arc<str>)> = Vec::new();
        for piece in pieces {
            let start = text.len();
            match piece {
                Piece::Text(t, style) => {
                    text.push_str(t);
                    let id = styles.iter().position(|s| s == style).unwrap_or_else(|| {
                        styles.push(style.clone());
                        styles.len() - 1
                    });
                    spans.push((start..text.len(), id));
                }
                Piece::Picture(p) => {
                    text.push('\u{fffc}');
                    pictures.push((start, p.clone()));
                }
                Piece::Break => text.push('\n'),
                Piece::Anchor(a) => anchors.push((start, a.clone())),
            }
        }
        if text.trim().is_empty() && pictures.is_empty() {
            return Vec::new();
        }

        let (runs, glyphs, mut atoms) = self.shape(&text, &styles, &spans, &pictures, spec);
        for (at, kind) in unicode_linebreak::linebreaks(&text) {
            let i = atoms.partition_point(|a| a.text.end < at);
            if let Some(atom) = atoms.get_mut(i)
                && atom.text.end == at
            {
                atom.allow = true;
                atom.must =
                    kind == unicode_linebreak::BreakOpportunity::Mandatory && at < text.len();
            }
        }

        let mut out: Vec<Line> = Vec::new();
        let mut from = 0;
        while from < atoms.len() {
            let limit = spec.width - if out.is_empty() { spec.first } else { 0.0 };
            let (mut used, mut to, mut good) = (0.0_f32, from, None);
            let mut forced = false;
            while to < atoms.len() {
                let a = &atoms[to];
                // A closing mark keeps only its inked half at the line end.
                let tail = if a.closing { a.width * 0.5 } else { 0.0 };
                if used + a.width - tail > limit + 0.01 && !a.space && to > from {
                    break;
                }
                used += a.width + a.gap;
                to += 1;
                if a.must {
                    good = Some(to);
                    forced = true;
                    break;
                }
                if a.allow {
                    good = Some(to);
                }
            }
            let end = if to >= atoms.len() && !forced {
                atoms.len()
            } else {
                good.unwrap_or(to).max(from + 1)
            };
            let last = end >= atoms.len() || forced;
            let line = self.place(
                &atoms[from..end],
                &runs,
                &glyphs,
                &text,
                &styles,
                &pictures,
                spec,
                (limit, spec.width - limit, last),
            );
            out.push(line);
            let next = atoms.get(end).map_or(usize::MAX, |a| a.text.start);
            if let Some(line) = out.last_mut() {
                anchors.retain(|(at, name)| {
                    let here = *at < next;
                    if here {
                        line.anchors.push(name.clone());
                    }
                    !here
                });
            }
            from = end;
        }
        out
    }

    #[allow(clippy::type_complexity)]
    fn shape(
        &mut self,
        text: &str,
        styles: &[Style],
        spans: &[(std::ops::Range<usize>, usize)],
        pictures: &[(usize, Picture)],
        spec: &TextSpec,
    ) -> (Vec<Run>, Vec<KrillaGlyph>, Vec<Atom>) {
        let mut runs: Vec<Run> = Vec::new();
        let mut glyphs: Vec<KrillaGlyph> = Vec::new();
        let mut atoms: Vec<Atom> = Vec::new();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut span = 0;
        let mut i = 0;
        while i < chars.len() {
            let (at, c) = chars[i];
            if c == '\u{fffc}'
                && let Some(n) = pictures.iter().position(|(p, _)| *p == at)
            {
                let (_, h) = pictures[n].1.fit(spec.width, spec.size * 2.4);
                let w = pictures[n].1.fit(spec.width, h).0;
                atoms.push(Atom {
                    width: w,
                    gap: 0.0,
                    run: usize::MAX,
                    glyphs: 0..0,
                    text: at..at + c.len_utf8(),
                    picture: Some(n),
                    space: false,
                    cjk: false,
                    closing: false,
                    allow: false,
                    must: false,
                });
                i += 1;
                continue;
            }
            if c == '\n' {
                atoms.push(Atom {
                    width: 0.0,
                    gap: 0.0,
                    run: usize::MAX,
                    glyphs: 0..0,
                    text: at..at + 1,
                    picture: None,
                    space: true,
                    cjk: false,
                    closing: false,
                    allow: true,
                    must: true,
                });
                i += 1;
                continue;
            }
            while span + 1 < spans.len() && spans[span].0.end <= at {
                span += 1;
            }
            let (span_end, style) = spans
                .get(span)
                .filter(|(r, _)| r.contains(&at))
                .map_or((text.len(), 0), |(r, s)| (r.end, *s));
            let look = &styles[style];
            let bold = look.bold || spec.bold;
            let context = |k: usize| {
                // Look past other shared marks: in `要……”` the text decides for all three.
                let near = |c: &char| !is_shared(*c);
                let before = chars[..k].iter().rev().take(8).map(|p| p.1).find(near);
                let after = chars[k + 1..].iter().take(8).map(|p| p.1).find(near);
                before.is_some_and(is_cjk) || after.is_some_and(is_cjk)
            };
            let face = self.fonts.pick(c, bold, look.italic, look.mono, context(i));
            let mut j = i + 1;
            while j < chars.len() {
                let (b, d) = chars[j];
                if b >= span_end || d == '\n' || d == '\u{fffc}' {
                    break;
                }
                // Spaces and marks stay with the face before them.
                let joins = d == ' ' && face <= MONO_FACE && face != KAI_FACE
                    || matches!(d, '\u{300}'..='\u{36f}' | '\u{fe0f}' | '\u{200d}');
                if !joins && self.fonts.pick(d, bold, look.italic, look.mono, context(j)) != face {
                    break;
                }
                j += 1;
            }
            let end = chars.get(j).map_or(text.len(), |p| p.0);
            let mut size = spec.size * if look.mono { 0.88 } else { 1.0 };
            let mut rise = 0.0;
            if look.script != 0 {
                let (lift, scale) = match look.script {
                    1 => (0.36, 0.68),
                    -1 => (-0.16, 0.68),
                    2 => (0.25, 0.5),
                    -2 => (-0.27, 0.5),
                    -3 => (0.04, 0.5),
                    _ => (0.6, 0.5),
                };
                rise = size * lift;
                size *= scale;
            }
            let face_info = self.fonts.face(face);
            runs.push(Run {
                font: face,
                size,
                rise,
                stroke: bold && !face_info.bold,
                slant: look.italic && !face_info.italic,
                style,
            });
            let base = glyphs.len();
            let shaped = face_info.shape(&text[at..end]);
            let em = face_info.units_per_em;
            let infos = shaped.glyph_infos();
            let positions = shaped.glyph_positions();
            let mut g = 0;
            while g < infos.len() {
                let cluster = infos[g].cluster as usize;
                let first = g;
                let mut advance = 0.0;
                while g < infos.len() && infos[g].cluster as usize == cluster {
                    advance += positions[g].x_advance as f32 / em;
                    g += 1;
                }
                let stop = infos.get(g).map_or(end - at, |n| n.cluster as usize);
                let range = at + cluster..at + stop.max(cluster);
                let lead = text[range.clone()].chars().next().unwrap_or(' ');
                let (dx, dy) = if face == KAI_FACE && "，。、；：！？".contains(lead) {
                    face_info.mainland_mark(infos[first].glyph_id as u16, lead)
                } else {
                    (0.0, 0.0)
                };
                for k in first..g {
                    glyphs.push(KrillaGlyph::new(
                        GlyphId::new(infos[k].glyph_id),
                        positions[k].x_advance as f32 / em,
                        positions[k].x_offset as f32 / em + dx,
                        positions[k].y_offset as f32 / em + dy,
                        0.0,
                        range.clone(),
                        None,
                    ));
                }
                atoms.push(Atom {
                    width: advance * size,
                    gap: 0.0,
                    run: runs.len() - 1,
                    glyphs: base + first..base + g,
                    text: range,
                    picture: None,
                    space: lead == ' '
                        || lead == '\u{3000}' && atoms.last().is_none_or(|a| a.space),
                    cjk: is_cjk(lead),
                    closing: closes(lead) && advance > 0.9,
                    allow: false,
                    must: false,
                });
            }
            i = j;
        }
        // Chinese typography: tighten neighbouring marks, open up Chinese next to Latin.
        for k in 1..atoms.len() {
            let (left, right) = atoms.split_at_mut(k);
            let (a, b) = (&mut left[k - 1], &right[0]);
            if a.run == usize::MAX || b.run == usize::MAX {
                continue;
            }
            let first = |r: &std::ops::Range<usize>| text[r.clone()].chars().next().unwrap_or(' ');
            let (x, y) = (first(&a.text), first(&b.text));
            let mono = styles[runs[a.run].style].mono || styles[runs[b.run].style].mono;
            if a.closing && (closes(y) || opens(y)) {
                a.gap = -0.5 * a.width;
            } else if !mono
                && ((a.cjk && !closes(x) && !opens(x) && y.is_ascii_alphanumeric())
                    || (b.cjk && !closes(y) && !opens(y) && x.is_ascii_alphanumeric()))
            {
                a.gap = 0.17 * spec.size;
            }
        }
        (runs, glyphs, atoms)
    }

    #[allow(clippy::too_many_arguments)]
    fn place(
        &self,
        atoms: &[Atom],
        runs: &[Run],
        glyphs: &[KrillaGlyph],
        text: &str,
        styles: &[Style],
        pictures: &[(usize, Picture)],
        spec: &TextSpec,
        (limit, start, last): (f32, f32, bool),
    ) -> Line {
        let solid = atoms
            .iter()
            .rposition(|a| !a.space)
            .map_or(0, |last| last + 1);
        let natural: f32 = atoms[..solid]
            .iter()
            .enumerate()
            .map(|(i, a)| a.width + if i + 1 < solid { a.gap } else { 0.0 })
            .sum();
        let slack = limit - natural;
        let (mut x, mut between_cjk, mut at_space) = (start, 0.0, 0.0);
        match spec.align {
            Align::Center => x += slack.max(0.0) * 0.5,
            Align::End => x += slack.max(0.0),
            Align::Start if spec.justify && !last && solid > 1 => {
                let weight = |i: usize| {
                    let (a, b) = (&atoms[i], &atoms[i + 1]);
                    if a.space {
                        3.0
                    } else if a.cjk && b.cjk {
                        1.0
                    } else {
                        0.0
                    }
                };
                let total: f32 = (0..solid - 1).map(weight).sum();
                if total > 0.0 {
                    let unit = slack / total;
                    // Ragged is better than a line full of holes.
                    if unit <= spec.size * 0.14 {
                        between_cjk = unit;
                        at_space = 3.0 * unit;
                    }
                }
            }
            Align::Start => {}
        }

        let mut line = Line {
            height: spec.size * spec.leading,
            ascent: spec.size * (spec.leading * 0.5 + 0.34),
            draws: Vec::new(),
            anchors: Vec::new(),
        };
        let tallest = atoms
            .iter()
            .filter_map(|a| a.picture)
            .map(|n| pictures[n].1.fit(spec.width, spec.size * 2.4).1)
            .fold(0.0, f32::max);
        if tallest > line.ascent {
            line.height += tallest - line.ascent;
            line.ascent = tallest;
        }
        let mut i = 0;
        while i < atoms.len() {
            let a = &atoms[i];
            if let Some(n) = a.picture {
                let (w, h) = pictures[n].1.fit(spec.width, spec.size * 2.4);
                if let Some(r) = rect(x, -h + spec.size * 0.12, w, h) {
                    line.draws.push(Draw::Picture(pictures[n].1.clone(), r));
                }
                x += a.width + a.gap;
                i += 1;
                continue;
            }
            if a.run == usize::MAX {
                i += 1;
                continue;
            }
            let run = &runs[a.run];
            let origin = x;
            let from = a.text.start;
            let mut out: Vec<KrillaGlyph> = Vec::new();
            let mut upto = from;
            while i < atoms.len() && atoms[i].run == a.run {
                let atom = &atoms[i];
                let mut extra = if i + 1 < solid { atom.gap } else { 0.0 };
                if i + 1 < solid {
                    if atom.space {
                        extra += at_space;
                    } else if atom.cjk && atoms[i + 1].cjk {
                        extra += between_cjk;
                    }
                }
                for k in atom.glyphs.clone() {
                    let mut g = glyphs[k].clone();
                    g.text_range = atom.text.start - from..atom.text.end - from;
                    if k + 1 == atom.glyphs.end {
                        g.x_advance += extra / run.size;
                    }
                    out.push(g);
                }
                upto = atom.text.end;
                x += atom.width + extra;
                i += 1;
            }
            let style = &styles[run.style];
            let color = if style.link.is_some() {
                LINK
            } else {
                spec.color
            };
            let ink_end = if i >= solid {
                start.max(
                    x - atoms[solid..i.max(solid)]
                        .iter()
                        .map(|a| a.width)
                        .sum::<f32>(),
                )
            } else {
                x
            };
            line.draws.push(Draw::Glyphs {
                x: origin,
                y: -run.rise,
                size: run.size,
                font: run.font,
                stroke: run.stroke,
                slant: run.slant,
                color,
                glyphs: out,
                text: text[from..upto].to_owned(),
            });
            let width = ink_end - origin;
            for (on, offset) in [(style.underline, 0.14), (style.strike, -0.28)] {
                if on && let Some(r) = rect(origin, offset * run.size, width, run.size * 0.055) {
                    line.draws.push(Draw::Box(r, color));
                }
            }
            if let Some(link) = &style.link
                && let Some(r) = rect(origin, -run.size * 0.92, width, run.size * 1.2)
            {
                line.draws.push(Draw::Link(r, link.clone()));
            }
        }
        line
    }

    fn put_line(&mut self, line: Line, x: f32) {
        let page = self.pages.len() - 1;
        for anchor in line.anchors {
            self.anchors.entry(anchor).or_insert((page, self.y));
        }
        let baseline = self.y + line.ascent;
        for item in line.draws {
            self.draw(shift(item, x, baseline));
        }
        self.y += line.height;
    }

    fn para(&mut self, para: &Para, novel: bool) {
        if para.is_blank() {
            for piece in &para.pieces {
                if let Piece::Anchor(a) = piece {
                    let here = (self.pages.len() - 1, self.y);
                    self.anchors.entry(a.clone()).or_insert(here);
                }
            }
            return;
        }
        let chinese = para.pieces.iter().any(|p| match p {
            Piece::Text(t, _) => t.chars().any(is_cjk),
            _ => false,
        });
        let heading = para.level > 0;
        let size = match para.level {
            0 => BODY,
            1 => 21.0,
            2 => 16.5,
            3 => 14.0,
            _ => BODY,
        };
        let leading = if heading {
            1.42
        } else if chinese {
            1.72
        } else {
            1.46
        };
        let quote = para.quote.min(6) as f32 * 14.0;
        let hang = if para.marker.is_some() { 17.0 } else { 0.0 };
        let left = quote + para.indent.min(12.0) * BODY + hang;
        let body = !heading && para.marker.is_none() && para.align == Align::Start;
        let first = if novel && chinese && body {
            2.0 * size
        } else {
            0.0
        };
        let spec = TextSpec {
            size,
            leading,
            width: (self.width() - left).max(72.0),
            first,
            align: para.align,
            justify: !heading && (chinese || novel),
            bold: heading,
            color: if para.quote > 0 { MUTED } else { INK },
        };
        let (before, after) = match para.level {
            0 if novel && chinese && body => (0.0, 1.5),
            0 if para.marker.is_some() => (0.0, 3.5),
            0 => (0.0, 8.0),
            1 => (10.0, 15.0),
            2 => (15.0, 8.0),
            _ => (11.0, 5.0),
        };
        if !self.at_top() {
            self.y += before;
        }
        let trimmed = trim_edges(&para.pieces);
        let lines = self.lines(&trimmed, &spec);
        let count = lines.len();
        if count == 0 {
            return;
        }
        // Keep a heading with the text below it, and never strand one line of a paragraph.
        let height = lines[0].height;
        self.room(if heading {
            height * count as f32 + 3.0 * BODY * 1.7
        } else {
            height * count.min(2) as f32
        });
        if heading {
            self.heads
                .push((para.level, para.plain(), self.pages.len() - 1, self.y));
        }
        let (page, end, depth) = self.quoted;
        if page == self.pages.len() - 1 && self.y - end < 10.0 {
            for level in 0..para.quote.min(depth) {
                let x = MARGIN_X + level as f32 * 14.0 + 1.0;
                if let Some(r) = rect(x, end, 2.0, self.y - end) {
                    self.draw(Draw::Box(r, RULE));
                }
            }
        }
        for (i, line) in lines.into_iter().enumerate() {
            if i > 0 {
                let rest = count - i;
                self.room(line.height * if rest == 2 && i > 1 { 2.0 } else { 1.0 });
            }
            if i == 0
                && let Some(marker) = &para.marker
            {
                let piece = [Piece::Text(marker.clone(), Style::default())];
                let mark = TextSpec {
                    width: 60.0,
                    first: 0.0,
                    align: Align::Start,
                    justify: false,
                    color: MUTED,
                    ..spec
                };
                if let Some(m) = self.lines(&piece, &mark).pop() {
                    let wide: f32 = 3.5 + marker_width(&m);
                    let baseline = self.y + line.ascent;
                    for item in m.draws {
                        self.draw(shift(item, MARGIN_X + left - wide, baseline));
                    }
                }
            }
            for level in 0..para.quote.min(6) {
                if let Some(r) = rect(
                    MARGIN_X + level as f32 * 14.0 + 1.0,
                    self.y - 0.3,
                    2.0,
                    line.height + 0.6,
                ) {
                    self.draw(Draw::Box(r, RULE));
                }
            }
            self.put_line(line, MARGIN_X + left);
        }
        self.quoted = (self.pages.len() - 1, self.y, para.quote.min(6));
        self.y += after;
    }

    fn code(&mut self, text: &str, bare: bool) {
        let size = if bare { 9.2 } else { 9.6 };
        let pad = if bare { 0.0 } else { 10.0 };
        let spec = TextSpec {
            size: size / 0.88,
            leading: 1.32,
            width: self.width() - 2.0 * pad,
            first: 0.0,
            align: Align::Start,
            justify: false,
            bold: false,
            color: INK,
        };
        let style = Style {
            mono: true,
            ..Style::default()
        };
        let strip = |s: &mut Self, h: f32| {
            if !bare && let Some(r) = rect(MARGIN_X, s.y - 0.25, s.width(), h + 0.5) {
                s.draw(Draw::Box(r, TINT));
            }
        };
        self.room(40.0);
        strip(self, pad * 0.8);
        self.y += pad * 0.8;
        for raw in text.trim_end().lines() {
            let raw = expand_tabs(raw);
            let mut lines = self.lines(&[Piece::Text(raw, style.clone())], &spec);
            if lines.is_empty() {
                lines.push(Line {
                    height: spec.size * spec.leading,
                    ascent: 0.0,
                    draws: Vec::new(),
                    anchors: Vec::new(),
                });
            }
            for line in lines {
                self.room(line.height);
                strip(self, line.height);
                self.put_line(line, MARGIN_X + pad);
            }
        }
        strip(self, pad * 0.8);
        self.y += pad * 0.8 + if bare { 0.0 } else { 10.0 };
    }

    fn picture(&mut self, picture: &Picture, alone: bool) {
        if alone {
            // A cover or plate takes the whole page.
            if !self.at_top() || !self.pages.last().is_none_or(Vec::is_empty) {
                self.turn();
            }
            let (w, h) = picture.fill(self.page.0, self.page.1);
            if let Some(r) = rect((self.page.0 - w) * 0.5, (self.page.1 - h) * 0.5, w, h) {
                self.draw(Draw::Picture(picture.clone(), r));
            }
            self.y = self.bottom();
            return;
        }
        let (w, h) = picture.fit(self.width(), self.bottom() - MARGIN_Y);
        self.room(h);
        if let Some(r) = rect(MARGIN_X + (self.width() - w) * 0.5, self.y, w, h) {
            self.draw(Draw::Picture(picture.clone(), r));
        }
        self.y += h + 11.0;
    }

    fn table(&mut self, rows: &[Row]) {
        let cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let size = if cols > 6 { 8.4 } else { 10.2 };
        let pad = 5.5;
        let base = |width: f32, bold: bool| TextSpec {
            size,
            leading: 1.42,
            width,
            first: 0.0,
            align: Align::Start,
            justify: false,
            bold,
            color: INK,
        };
        // Give each column its share by content, but never less than a few characters.
        let mut want = vec![size * 2.2; cols];
        for row in rows.iter().take(400) {
            for (c, cell) in row.cells.iter().enumerate() {
                let length: f32 = cell
                    .plain()
                    .chars()
                    .take(400)
                    .map(|ch| if is_cjk(ch) { 1.02 } else { 0.56 })
                    .sum();
                want[c] = want[c].max(length * size + 2.0 * pad);
            }
        }
        let total: f32 = want.iter().sum();
        let room = self.width();
        let widths: Vec<f32> = if total <= room {
            let stretch = if total > room * 0.6 {
                room / total
            } else {
                1.0
            };
            want.iter().map(|w| w * stretch).collect()
        } else {
            let floor = (room / cols as f32 * 0.6).min(size * 5.0);
            let rest = room - floor * cols as f32;
            let over: f32 = want.iter().map(|w| (w - floor).max(0.0).sqrt()).sum();
            want.iter()
                .map(|w| floor + rest * (w - floor).max(0.0).sqrt() / over.max(0.01))
                .collect()
        };
        let table_width: f32 = widths.iter().sum();
        let hair = |s: &mut Self| {
            if let Some(r) = rect(MARGIN_X, s.y, table_width, 0.6) {
                s.draw(Draw::Box(r, RULE));
            }
        };
        self.room(size * 4.0);
        hair(self);
        for row in rows {
            let mut cells: Vec<Vec<Line>> = Vec::new();
            for (c, cell) in row.cells.iter().enumerate() {
                let mut spec = base((widths[c] - 2.0 * pad).max(8.0), row.header);
                spec.align = cell.align;
                cells.push(self.lines(&trim_edges(&cell.pieces), &spec));
            }
            let tall = |c: &Vec<Line>| c.iter().map(|l| l.height).sum::<f32>();
            let height = cells.iter().map(tall).fold(size * 1.42, f32::max) + 2.0 * pad * 0.7;
            let page_room = self.bottom() - MARGIN_Y;
            if height > page_room {
                // A cell longer than a page continues below as ordinary text.
                for cell in cells {
                    for line in cell {
                        self.room(line.height);
                        self.put_line(line, MARGIN_X + pad);
                    }
                }
                hair(self);
                continue;
            }
            if self.y + height > self.bottom() {
                self.turn();
                hair(self);
            }
            let top = self.y;
            if row.header
                && let Some(r) = rect(MARGIN_X, top + 0.6, table_width, height - 0.6)
            {
                self.draw(Draw::Box(r, TINT));
            }
            let mut x = MARGIN_X;
            for (c, cell) in cells.into_iter().enumerate() {
                self.y = top + pad * 0.7;
                for line in cell {
                    self.put_line(line, x + pad);
                }
                x += widths[c];
            }
            self.y = top + height;
            hair(self);
        }
        self.y += 12.0;
    }

    fn run(&mut self, book: &Book) {
        if book.wide_table {
            for block in &book.blocks {
                if let Block::Table(rows) = block {
                    let cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(1);
                    self.page.0 = (cols as f32 * 92.0 + 2.0 * MARGIN_X).clamp(PAGE.0, 2400.0);
                }
            }
        }
        let blocks = &book.blocks;
        for (i, block) in blocks.iter().enumerate() {
            let edge = |b: Option<&Block>| matches!(b, None | Some(Block::PageBreak));
            match block {
                Block::Para(p) => self.para(p, book.novel),
                Block::Code(t) => self.code(t, book.code_pages),
                Block::Picture(p) => {
                    let before = blocks[..i]
                        .iter()
                        .rev()
                        .find(|b| !matches!(b, Block::Anchor(_)));
                    let after = blocks[i + 1..]
                        .iter()
                        .find(|b| !matches!(b, Block::Anchor(_)));
                    let alone = book.novel && edge(before) && edge(after) && blocks.len() > 1;
                    self.picture(p, alone);
                }
                Block::Table(rows) => self.table(rows),
                Block::Rule => {
                    self.room(24.0);
                    self.y += 9.0;
                    if let Some(r) = rect(MARGIN_X, self.y, self.width(), 0.7) {
                        self.draw(Draw::Box(r, RULE));
                    }
                    self.y += 14.0;
                }
                Block::PageBreak => {
                    if !self.pages.last().is_none_or(Vec::is_empty) {
                        self.turn();
                    }
                }
                Block::Anchor(a) => {
                    let here = (self.pages.len() - 1, self.y);
                    self.anchors.entry(a.clone()).or_insert(here);
                }
            }
        }
        if self.pages.len() > 1 && self.pages.last().is_some_and(Vec::is_empty) {
            self.pages.pop();
        }
    }
}

fn marker_width(line: &Line) -> f32 {
    line.draws
        .iter()
        .map(|d| match d {
            Draw::Glyphs {
                x, size, glyphs, ..
            } => x + glyphs.iter().map(|g| g.x_advance * size).sum::<f32>(),
            _ => 0.0,
        })
        .fold(0.0, f32::max)
}

fn shift(item: Draw, dx: f32, dy: f32) -> Draw {
    let mv = |r: Rect| rect(r.left() + dx, r.top() + dy, r.width(), r.height()).unwrap_or(r);
    match item {
        Draw::Glyphs {
            x,
            y,
            size,
            font,
            stroke,
            slant,
            color,
            glyphs,
            text,
        } => Draw::Glyphs {
            x: x + dx,
            y: y + dy,
            size,
            font,
            stroke,
            slant,
            color,
            glyphs,
            text,
        },
        Draw::Picture(p, r) => Draw::Picture(p, mv(r)),
        Draw::Box(r, c) => Draw::Box(mv(r), c),
        Draw::Link(r, l) => Draw::Link(mv(r), l),
    }
}

fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let n = 4 - col % 4;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else if !c.is_control() {
            out.push(c);
            col += 1;
        }
    }
    out
}

/// Drop blank space at both ends so that indents and centring are exact.
fn trim_edges(pieces: &[Piece]) -> Vec<Piece> {
    let mut out: Vec<Piece> = pieces
        .iter()
        .map(|p| match p {
            Piece::Text(t, s) => Piece::Text(t.clone(), s.clone()),
            Piece::Picture(p) => Piece::Picture(p.clone()),
            Piece::Break => Piece::Break,
            Piece::Anchor(a) => Piece::Anchor(a.clone()),
        })
        .collect();
    for p in &mut out {
        match p {
            Piece::Text(t, _) => {
                *t = t.trim_start().to_owned();
                if !t.is_empty() {
                    break;
                }
            }
            Piece::Picture(_) => break,
            _ => {}
        }
    }
    while matches!(out.last(), Some(Piece::Break))
        || matches!(out.last(), Some(Piece::Text(t, _)) if t.trim().is_empty())
    {
        out.pop();
    }
    if let Some(Piece::Text(t, _)) = out.last_mut() {
        t.truncate(t.trim_end().len());
    }
    out
}

fn paint(c: [u8; 3]) -> krilla::paint::Paint {
    rgb::Color::new(c[0], c[1], c[2]).into()
}

fn fill(c: [u8; 3]) -> Fill {
    Fill {
        paint: paint(c),
        ..Fill::default()
    }
}

fn draw_page(surface: &mut Surface<'_>, items: &[Draw], fonts: &FontBook) {
    for item in items {
        match item {
            Draw::Glyphs {
                x,
                y,
                size,
                font,
                stroke,
                slant,
                color,
                glyphs,
                text,
            } => {
                surface.set_fill(Some(fill(*color)));
                surface.set_stroke(stroke.then(|| Stroke {
                    paint: paint(*color),
                    width: size * 0.034,
                    ..Stroke::default()
                }));
                // Slant around the baseline so the text stays selectable in place.
                let at = if *slant {
                    surface.push_transform(&Transform::from_row(1.0, 0.0, -0.21, 1.0, *x, *y));
                    Point::from_xy(0.0, 0.0)
                } else {
                    Point::from_xy(*x, *y)
                };
                surface.draw_glyphs(
                    at,
                    glyphs,
                    fonts.face(*font).font.clone(),
                    text,
                    *size,
                    false,
                );
                if *slant {
                    surface.pop();
                }
                surface.set_stroke(None);
            }
            Draw::Picture(p, r) => p.draw(surface, *r),
            Draw::Box(r, c) => {
                let mut path = PathBuilder::new();
                path.push_rect(*r);
                if let Some(path) = path.finish() {
                    surface.set_fill(Some(fill(*c)));
                    surface.set_stroke(None);
                    surface.draw_path(&path);
                }
            }
            Draw::Link(..) => {}
        }
    }
}

fn outline(items: &[(u8, String, usize, f32)]) -> Outline {
    // Build the tree from the end so that each node owns the deeper ones after it.
    fn take(items: &[(u8, String, usize, f32)], i: &mut usize, floor: u8) -> Vec<OutlineNode> {
        let mut out = Vec::new();
        while let Some((level, title, page, y)) = items.get(*i) {
            if *level <= floor {
                break;
            }
            *i += 1;
            let top = Point::from_xy(0.0, (y - 12.0).max(0.0));
            let mut node = OutlineNode::new(title.clone(), XyzDestination::new(*page, top));
            for child in take(items, i, *level) {
                node.push_child(child);
            }
            out.push(node);
        }
        out
    }
    let mut outline = Outline::new();
    let mut i = 0;
    for node in take(items, &mut i, 0) {
        outline.push_child(node);
    }
    outline
}

fn metadata(title: Option<&str>, author: Option<&str>) -> Metadata {
    let mut meta = Metadata::new().creator("Yejian Reader".to_owned());
    if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
        meta = meta.title(t.trim().to_owned());
    }
    if let Some(a) = author.filter(|a| !a.trim().is_empty()) {
        meta = meta.authors(vec![a.trim().to_owned()]);
    }
    meta
}

fn failed(e: impl std::fmt::Debug) -> YejianError {
    YejianError::import_with_detail(ImportErrorKind::PdfGenerationFailed, format!("{e:?}"))
}

pub(super) fn book_to_pdf(book: &Book, fonts: &mut FontBook) -> Result<Vec<u8>> {
    let mut setter = Setter::new(fonts);
    setter.run(book);
    let Setter {
        pages,
        anchors,
        heads,
        page: (w, h),
        ..
    } = setter;
    let mut doc = krilla::Document::new();
    doc.set_metadata(metadata(book.title.as_deref(), book.author.as_deref()));
    let settings = PageSettings::from_wh(w, h).ok_or_else(|| failed("page size"))?;
    for items in &pages {
        let mut page = doc.start_page_with(settings.clone());
        let mut surface = page.surface();
        draw_page(&mut surface, items, fonts);
        surface.finish();
        for item in items {
            let Draw::Link(r, to) = item else { continue };
            let target = if let Some(name) = to.strip_prefix('#') {
                // A missing chapter fragment still leads to its file.
                let known = anchors.get(name).or_else(|| {
                    name.rsplit_once('#')
                        .and_then(|(file, _)| anchors.get(file))
                });
                let Some((p, y)) = known else { continue };
                let top = Point::from_xy(0.0, (y - 12.0).max(0.0));
                Target::Destination(XyzDestination::new(*p, top).into())
            } else {
                Target::Action(Action::Link(LinkAction::new(to.to_string())))
            };
            page.add_annotation(Annotation::new_link(LinkAnnotation::new(*r, target), None));
        }
        page.finish();
    }
    let mut toc: Vec<(u8, String, usize, f32)> = book
        .toc
        .iter()
        .filter_map(|(level, title, name)| {
            let (p, y) = anchors.get(name).or_else(|| {
                name.rsplit_once('#')
                    .and_then(|(file, _)| anchors.get(file))
            })?;
            Some((*level, title.clone(), *p, *y))
        })
        .collect();
    if toc.is_empty() {
        toc = heads;
    }
    toc.retain(|(_, title, ..)| !title.trim().is_empty());
    if !toc.is_empty() {
        doc.set_outline(outline(&toc));
    }
    doc.finish().map_err(failed)
}

/// One picture per page at its own proportions, embedded without resampling.
pub(super) fn pictures_to_pdf(
    pictures: &[(Option<String>, Picture)],
    comic: bool,
    title: Option<&str>,
) -> Result<Vec<u8>> {
    let mut doc = krilla::Document::new();
    doc.set_metadata(metadata(title, None));
    for (_, picture) in pictures {
        let (w, h) = picture.page(comic);
        let settings = PageSettings::from_wh(w, h).ok_or_else(|| failed("page size"))?;
        let mut page = doc.start_page_with(settings);
        let mut surface = page.surface();
        if let Some(r) = rect(0.0, 0.0, w, h) {
            picture.draw(&mut surface, r);
        }
        surface.finish();
        page.finish();
    }
    let parts: Vec<(u8, String, usize, f32)> = pictures
        .iter()
        .enumerate()
        .filter_map(|(i, (name, _))| Some((1, name.clone()?, i, 0.0)))
        .collect();
    if parts.len() > 1 {
        doc.set_outline(outline(&parts));
    }
    doc.finish().map_err(failed)
}

pub(super) fn draw_image(
    surface: &mut Surface<'_>,
    image: &krilla::image::Image,
    r: Rect,
    turn: image::metadata::Orientation,
) {
    use image::metadata::Orientation as O;
    let (w, h) = (r.width(), r.height());
    // Map the unit square of the stored pixels onto the upright page.
    let t = match turn {
        O::NoTransforms => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        O::FlipHorizontal => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        O::Rotate180 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        O::FlipVertical => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        O::Rotate90FlipH => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        O::Rotate90 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        O::Rotate270FlipH => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        O::Rotate270 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
    };
    let Some(unit) = Size::from_wh(1.0, 1.0) else {
        return;
    };
    surface.push_transform(&Transform::from_row(w, 0.0, 0.0, h, r.left(), r.top()));
    surface.push_transform(&Transform::from_row(t[0], t[1], t[2], t[3], t[4], t[5]));
    surface.draw_image(image.clone(), unit);
    surface.pop();
    surface.pop();
}
