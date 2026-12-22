//! Faces for documents that bring no fonts of their own.
//!
//! The bundled faces come first so that a document has the same pages on every device.
//! Characters they lack come from the system (desktop) or stay blank (browser).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Yejian Kai: GB 2312 Kaishu for Chinese text and the brand.
pub static KAI: &[u8] = include_bytes!("../../../yejian-desktop/assets/fonts/YejianKai.ttf");
static SERIF: &[u8] =
    include_bytes!("../../../yejian-desktop/assets/fonts/YejianSerif-Regular.otf");
static SERIF_BOLD: &[u8] =
    include_bytes!("../../../yejian-desktop/assets/fonts/YejianSerif-Bold.otf");
static SERIF_ITALIC: &[u8] =
    include_bytes!("../../../yejian-desktop/assets/fonts/YejianSerif-Italic.otf");
static SERIF_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../yejian-desktop/assets/fonts/YejianSerif-BoldItalic.otf");

pub(super) const BUNDLED: [&[u8]; 7] = [
    SERIF,
    SERIF_BOLD,
    SERIF_ITALIC,
    SERIF_BOLD_ITALIC,
    KAI,
    epaint_default_fonts::HACK_REGULAR,
    epaint_default_fonts::NOTO_EMOJI_REGULAR,
];
pub(super) const KAI_FACE: usize = 4;
pub(super) const MONO_FACE: usize = 5;
const EMOJI_FACE: usize = 6;

pub(super) struct Face {
    pub font: krilla::text::Font,
    shaper: rustybuzz::Face<'static>,
    pub units_per_em: f32,
    pub bold: bool,
    pub italic: bool,
}

impl Face {
    fn new(data: &'static [u8], index: u32, bold: bool, italic: bool) -> Option<Self> {
        let shaper = rustybuzz::Face::from_slice(data, index)?;
        Some(Self {
            font: krilla::text::Font::new(data.into(), index)?,
            units_per_em: shaper.units_per_em() as f32,
            shaper,
            bold,
            italic,
        })
    }

    fn has(&self, c: char) -> bool {
        self.shaper.glyph_index(c).is_some_and(|g| g.0 != 0)
    }

    /// How far to move a mark that UKai centres, as in Taiwan, to the lower left of its cell.
    pub fn mainland_mark(&self, glyph: u16, mark: char) -> (f32, f32) {
        let id = rustybuzz::ttf_parser::GlyphId(glyph);
        let Some(ink) = self.shaper.glyph_bounding_box(id) else {
            return (0.0, 0.0);
        };
        let (left, low) = (ink.x_min as f32, ink.y_min as f32);
        let em = self.units_per_em;
        let dy = match mark {
            '，' => -0.12 - low / em,
            '。' | '、' => -0.06 - low / em,
            _ => 0.0,
        };
        (0.1 - left / em, dy)
    }

    pub fn shape(&self, text: &str) -> rustybuzz::GlyphBuffer {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        if text.contains('—') && !self.has('—') {
            // A box-drawing line fills its cell, so a Chinese double dash has no gap.
            // Both characters take three bytes, which keeps the clusters right.
            buffer.push_str(&text.replace('—', "─"));
        } else {
            buffer.push_str(text);
        }
        // Lines are built left to right, so clusters must ascend.
        buffer.set_direction(rustybuzz::Direction::LeftToRight);
        rustybuzz::shape(&self.shaper, &[], buffer)
    }
}

/// Marks that Chinese and Latin text share.
pub(super) const fn is_shared(c: char) -> bool {
    matches!(
        c,
        '\u{2014}' | '\u{2015}' | '\u{2018}'..='\u{201d}' | '\u{2026}' | '·'
    )
}

pub(super) struct FontBook {
    faces: Vec<Face>,
    /// Characters outside the bundled faces, resolved once: the face, and whether it has them.
    others: HashMap<char, (usize, bool)>,
    #[cfg(not(target_arch = "wasm32"))]
    system: Option<System>,
    pub missing: std::collections::BTreeSet<char>,
}

/// Chinese, Japanese and Korean text, including full-width punctuation.
pub(super) fn is_cjk(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

impl FontBook {
    fn new() -> Self {
        let faces = BUNDLED
            .iter()
            .enumerate()
            .map(|(i, data)| {
                Face::new(data, 0, i == 1 || i == 3, i == 2 || i == 3).expect("bundled font")
            })
            .collect();
        Self {
            faces,
            others: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            system: None,
            missing: Default::default(),
        }
    }

    pub fn shared() -> &'static Mutex<Self> {
        static BOOK: OnceLock<Mutex<FontBook>> = OnceLock::new();
        BOOK.get_or_init(|| Mutex::new(Self::new()))
    }

    pub fn face(&self, i: usize) -> &Face {
        &self.faces[i]
    }

    pub fn pick(&mut self, c: char, bold: bool, italic: bool, mono: bool, chinese: bool) -> usize {
        let serif = usize::from(bold) + 2 * usize::from(italic);
        // Quotes, dashes and ellipses are full width in Chinese and narrow in English.
        let first = if mono {
            MONO_FACE
        } else if c == '—' && chinese {
            // `shape` draws it, although the font has no such character.
            return KAI_FACE;
        } else if is_cjk(c) || is_shared(c) && chinese {
            KAI_FACE
        } else {
            serif
        };
        for face in [first, serif, 0, KAI_FACE, MONO_FACE] {
            if self.faces[face].has(c) {
                return face;
            }
        }
        let (face, found) = match self.others.get(&c) {
            Some(known) => *known,
            None => {
                let known = self.fallback(c);
                self.others.insert(c, known);
                known
            }
        };
        // Every document counts its own, also when an earlier one had the same character.
        if !found && self.missing.len() < 4096 {
            self.missing.insert(c);
        }
        face
    }

    fn fallback(&mut self, c: char) -> (usize, bool) {
        let invisible = c.is_control()
            || c.is_whitespace()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
                | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' | '\u{ad}');
        if invisible {
            return (0, true);
        }
        if self.faces[EMOJI_FACE].has(c) {
            return (EMOJI_FACE, true);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            for (i, face) in self.faces.iter().enumerate().skip(BUNDLED.len()) {
                if face.has(c) {
                    return (i, true);
                }
            }
            let system = self.system.get_or_insert_with(System::load);
            if let Some(face) = system.find(c) {
                self.faces.push(face);
                return (self.faces.len() - 1, true);
            }
        }
        (if is_cjk(c) { KAI_FACE } else { 0 }, false)
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct System {
    db: usvg::fontdb::Database,
    order: Vec<usvg::fontdb::ID>,
}

#[cfg(not(target_arch = "wasm32"))]
impl System {
    fn load() -> Self {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        // Song and Ming faces sit best next to Kaishu; the rest fill in rare scripts.
        const LIKED: [&str; 12] = [
            "Songti SC",
            "STSong",
            "SimSun",
            "SimSun-ExtB",
            "Noto Serif CJK SC",
            "Source Han Serif SC",
            "PingFang SC",
            "Microsoft YaHei",
            "Noto Sans CJK SC",
            "Hiragino Mincho ProN",
            "Apple Symbols",
            "Segoe UI Symbol",
        ];
        let mut ranked: Vec<(usize, u16, usvg::fontdb::ID)> = db
            .faces()
            .filter(|f| f.style == usvg::fontdb::Style::Normal)
            .map(|f| {
                let rank = LIKED
                    .iter()
                    .position(|n| f.families.iter().any(|(name, _)| name == n))
                    .unwrap_or(LIKED.len());
                (rank, f.weight.0.abs_diff(400), f.id)
            })
            .collect();
        ranked.sort_by_key(|(rank, weight, _)| (*rank, *weight));
        let order = ranked.into_iter().map(|(.., id)| id).collect();
        Self { db, order }
    }

    fn find(&mut self, c: char) -> Option<Face> {
        let id = self.order.iter().copied().find(|id| {
            self.db
                .with_face_data(*id, |data, index| {
                    rustybuzz::ttf_parser::Face::parse(data, index)
                        .is_ok_and(|f| f.glyph_index(c).is_some_and(|g| g.0 != 0))
                })
                .unwrap_or(false)
        })?;
        // Few faces are ever needed, and each is loaded once for the life of the process.
        let (data, index) = self
            .db
            .with_face_data(id, |data, index| (data.to_vec(), index))?;
        Face::new(Box::leak(data.into_boxed_slice()), index, false, false)
    }
}

/// Font database for SVG text, with the bundled faces as defaults.
pub(super) fn svg_fonts() -> std::sync::Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<std::sync::Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            for data in BUNDLED {
                db.load_font_source(usvg::fontdb::Source::Binary(std::sync::Arc::new(data)));
            }
            #[cfg(not(target_arch = "wasm32"))]
            db.load_system_fonts();
            db.set_serif_family("Yejian Serif");
            db.set_sans_serif_family("Yejian Serif");
            db.set_monospace_family("Hack");
            std::sync::Arc::new(db)
        })
        .clone()
}
