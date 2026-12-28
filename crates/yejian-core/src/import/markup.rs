//! Reads HTML, XHTML, FictionBook, Markdown and plain text into blocks.

use std::collections::HashMap;
use std::sync::Arc;

use html5gum::{DefaultEmitter, Token, Tokenizer};

use super::fonts::is_cjk;
use super::picture::Picture;
use super::typeset::{Align, Block, Book, Para, Piece, Row, Style};

/// Finds the bytes of a picture named in the document. Never touches the network.
pub(super) type Finder<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

const MAX_BLOCKS: usize = 400_000;

/// The few CSS declarations that change how a page reads.
#[derive(Clone, Copy, Default)]
struct Css {
    bold: Option<bool>,
    italic: Option<bool>,
    align: Option<Align>,
    hidden: bool,
}

impl Css {
    fn parse(body: &str) -> Self {
        let mut css = Self::default();
        for part in body.split(';') {
            let Some((name, value)) = part.split_once(':') else {
                continue;
            };
            let value = value.trim().to_ascii_lowercase();
            let value = value.trim_end_matches("!important").trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "font-weight" => {
                    css.bold = Some(
                        value.starts_with("bold") || value.parse::<u32>().is_ok_and(|n| n >= 600),
                    );
                }
                "font-style" => css.italic = Some(value == "italic" || value == "oblique"),
                "text-align" => {
                    css.align = match value {
                        "center" => Some(Align::Center),
                        "right" | "end" => Some(Align::End),
                        _ => Some(Align::Start),
                    }
                }
                "display" => css.hidden = value == "none",
                _ => {}
            }
        }
        css
    }

    fn over(self, base: Self) -> Self {
        Self {
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            align: self.align.or(base.align),
            hidden: self.hidden || base.hidden,
        }
    }
}

/// `.class`, `tag` and `tag.class` selectors. Anything more specific is left out.
#[derive(Default)]
pub(super) struct Sheet(HashMap<String, Css>);

impl Sheet {
    pub fn add(&mut self, css: &str) {
        let mut rest = css;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}').map(|c| open + c) else {
                break;
            };
            let (selectors, body) = (&rest[..open], &rest[open + 1..close]);
            rest = &rest[close + 1..];
            let selectors = selectors.rsplit("*/").next().unwrap_or(selectors);
            if selectors.contains('@') || self.0.len() > 20_000 {
                continue;
            }
            let css = Css::parse(body);
            for s in selectors.split(',') {
                let s = s.trim();
                if !s.is_empty() && !s.contains([' ', '>', '+', '~', ':', '[', '#', '*']) {
                    let old = self.0.get(s).copied().unwrap_or_default();
                    self.0.insert(s.to_owned(), css.over(old));
                }
            }
        }
    }

    fn look(&self, tag: &str, classes: &str, inline: &str) -> Css {
        let get = |k: &str| self.0.get(k).copied().unwrap_or_default();
        let mut css = get(tag);
        for class in classes.split_whitespace() {
            css = get(&format!(".{class}")).over(css);
            css = get(&format!("{tag}.{class}")).over(css);
        }
        if !inline.is_empty() {
            css = Css::parse(inline).over(css);
        }
        css
    }
}

struct Open {
    tag: String,
    style: Style,
    align: Align,
    hidden: bool,
    pre: bool,
    quote: u8,
}

#[derive(Default)]
struct Table {
    rows: Vec<Row>,
    cell: bool,
    depth: usize,
}

/// Turns a stream of tags and text into blocks.
pub(super) struct Reader<'a> {
    pub blocks: Vec<Block>,
    pub title: String,
    pub skipped_local_images: usize,
    find: Finder<'a>,
    sheet: &'a Sheet,
    /// Makes link targets unique across the files of a book.
    link: &'a dyn Fn(&str) -> Option<Arc<str>>,
    anchor: &'a dyn Fn(&str) -> Arc<str>,
    open: Vec<Open>,
    pieces: Vec<Piece>,
    lists: Vec<Option<u32>>,
    marker: Option<String>,
    level: u8,
    table: Option<Table>,
    in_title: bool,
    keep_nav: bool,
}

const VOID: [&str; 12] = [
    "br", "hr", "img", "input", "link", "meta", "col", "area", "base", "wbr", "source", "embed",
];

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "aside" | "figure"
            | "figcaption" | "address" | "dl" | "dt" | "dd" | "li" | "ul" | "ol" | "blockquote"
            | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "table" | "pre" | "hr" | "center"
            | "body" | "tr" | "details" | "summary" | "form" | "fieldset" | "nav"
            // FictionBook
            | "title" | "subtitle" | "epigraph" | "cite" | "poem" | "stanza" | "v"
            | "text-author" | "empty-line" | "annotation"
    )
}

impl<'a> Reader<'a> {
    pub fn new(
        find: Finder<'a>,
        sheet: &'a Sheet,
        link: &'a dyn Fn(&str) -> Option<Arc<str>>,
        anchor: &'a dyn Fn(&str) -> Arc<str>,
        keep_nav: bool,
    ) -> Self {
        Self {
            blocks: Vec::new(),
            title: String::new(),
            skipped_local_images: 0,
            find,
            sheet,
            link,
            anchor,
            open: Vec::new(),
            pieces: Vec::new(),
            lists: Vec::new(),
            marker: None,
            level: 0,
            table: None,
            in_title: false,
            keep_nav,
        }
    }

    /// `strict` follows XHTML, where `<title/>` is an empty element.
    pub fn html(&mut self, source: &str, strict: bool) {
        let mut emitter = DefaultEmitter::default();
        emitter.naively_switch_states(!strict);
        for token in Tokenizer::new_with_emitter(source, emitter) {
            let Ok(token) = token;
            if self.blocks.len() > MAX_BLOCKS {
                break;
            }
            match token {
                Token::StartTag(t) => {
                    let name = String::from_utf8_lossy(&t.name).into_owned();
                    let attrs: HashMap<String, String> = t
                        .attributes
                        .iter()
                        .map(|(k, v)| {
                            (
                                String::from_utf8_lossy(k).into_owned(),
                                String::from_utf8_lossy(v).into_owned(),
                            )
                        })
                        .collect();
                    let tag = name.rsplit(':').next().unwrap_or(&name);
                    self.start(tag, &|k| attrs.get(k).map(String::as_str));
                    if t.self_closing && strict && !VOID.contains(&tag) {
                        self.end(tag);
                    }
                }
                Token::EndTag(t) => {
                    let name = String::from_utf8_lossy(&t.name);
                    self.end(name.rsplit(':').next().unwrap_or(&name));
                }
                Token::String(s) => self.text(&String::from_utf8_lossy(&s)),
                _ => {}
            }
        }
        self.finish();
    }

    fn style(&self) -> Style {
        self.open
            .last()
            .map(|o| o.style.clone())
            .unwrap_or_default()
    }

    fn close_to(&mut self, tag: &str, stop: &[&str]) {
        if let Some(i) = self.open.iter().rposition(|o| o.tag == tag)
            && !self.open[i + 1..]
                .iter()
                .any(|o| stop.contains(&o.tag.as_str()))
        {
            while self.open.len() > i {
                let top = self.open.last().map(|o| o.tag.clone()).unwrap_or_default();
                self.end(&top);
            }
        }
    }

    pub fn start<'b>(&mut self, tag: &str, attr: &dyn Fn(&str) -> Option<&'b str>) {
        // Tags whose end is often left out.
        match tag {
            "li" => self.close_to("li", &["ul", "ol"]),
            "dt" | "dd" => {
                self.close_to("dt", &["dl"]);
                self.close_to("dd", &["dl"]);
            }
            "td" | "th" | "tr" => {
                self.close_to("td", &["table"]);
                self.close_to("th", &["table"]);
                if tag == "tr" {
                    self.close_to("tr", &["table"]);
                }
            }
            _ if is_block(tag) => self.close_to("p", &["table", "li", "blockquote"]),
            _ => {}
        }
        let base = self.open.last();
        let mut style = self.style();
        let mut align = base.map_or(Align::Start, |o| o.align);
        let mut hidden = base.is_some_and(|o| o.hidden);
        let mut pre = base.is_some_and(|o| o.pre);
        let mut quote = base.map_or(0, |o| o.quote);
        let css = self.sheet.look(
            tag,
            attr("class").unwrap_or_default(),
            attr("style").unwrap_or_default(),
        );
        if is_block(tag) {
            self.flush();
        }
        if let Some(id) = attr("id").or_else(|| if tag == "a" { attr("name") } else { None })
            && !hidden
        {
            self.pieces.push(Piece::Anchor((self.anchor)(id)));
        }
        hidden |= css.hidden || attr("hidden").is_some();
        match tag {
            "script" | "style" | "template" | "noscript" | "iframe" | "button" | "select"
            | "object" | "audio" | "video" | "rp" | "binary" | "description" => hidden = true,
            "nav" if !self.keep_nav => hidden = true,
            "title" if self.open.iter().any(|o| o.tag == "head") || self.open.is_empty() => {
                self.in_title = true;
                hidden = true;
            }
            "b" | "strong" => style.bold = true,
            "i" | "em" | "cite" | "dfn" | "var" | "emphasis" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "del" | "strike" | "strikethrough" => style.strike = true,
            "code" | "kbd" | "samp" | "tt" => style.mono = true,
            "sup" | "rt" => style.script = 1,
            "sub" => style.script = -1,
            "a" => {
                if let Some(href) = attr("href").or_else(|| attr("l:href")) {
                    style.link = (self.link)(href);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.level = tag.as_bytes()[1] - b'0';
            }
            "title" => {
                let depth = self.open.iter().filter(|o| o.tag == "section").count();
                self.level = (depth.max(1) as u8).min(6);
                align = Align::Center;
            }
            "subtitle" => {
                align = Align::Center;
                style.bold = true;
            }
            "summary" | "dt" => style.bold = true,
            "blockquote" | "epigraph" => quote += 1,
            "center" | "figcaption" => align = Align::Center,
            "text-author" => align = Align::End,
            "pre" => {
                pre = true;
                style.mono = true;
            }
            "ul" | "ol" => {
                let first = attr("start").and_then(|s| s.parse().ok()).unwrap_or(1);
                self.lists.push((tag == "ol").then_some(first));
            }
            "li" if !hidden => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => ["•", "◦", "▪"][self.lists.len().saturating_sub(1) % 3].to_owned(),
                });
            }
            "br" => {
                if !hidden {
                    self.pieces.push(if pre {
                        Piece::Text("\n".into(), style.clone())
                    } else {
                        Piece::Break
                    });
                }
            }
            "empty-line" if !hidden => self.blocks.push(Block::Para(Para::default())),
            "hr" if !hidden => self.push(Block::Rule),
            "img" | "image" if !hidden => {
                let src = attr("src")
                    .or_else(|| attr("xlink:href"))
                    .or_else(|| attr("l:href"))
                    .or_else(|| attr("href"));
                self.picture(src.unwrap_or_default(), attr("alt").unwrap_or_default());
            }
            "table" if !hidden => match &mut self.table {
                Some(t) => t.depth += 1,
                None => self.table = Some(Table::default()),
            },
            "tr" if !hidden => {
                if let Some(t) = &mut self.table
                    && t.depth == 0
                {
                    t.rows.push(Row {
                        cells: Vec::new(),
                        header: true,
                    });
                }
            }
            "td" | "th" if !hidden => {
                if let Some(t) = &mut self.table
                    && t.depth == 0
                {
                    t.cell = true;
                    if t.rows.is_empty() {
                        t.rows.push(Row {
                            cells: Vec::new(),
                            header: true,
                        });
                    }
                    if tag == "td"
                        && let Some(row) = t.rows.last_mut()
                    {
                        row.header = false;
                    }
                    self.pieces.clear();
                }
            }
            _ => {}
        }
        if let Some(b) = css.bold {
            style.bold = b;
        }
        if let Some(i) = css.italic {
            style.italic = i;
        }
        if let Some(side) = attr("align") {
            align = match side.to_ascii_lowercase().as_str() {
                "center" => Align::Center,
                "right" => Align::End,
                _ => align,
            };
        }
        align = css.align.unwrap_or(align);
        if VOID.contains(&tag) {
            return;
        }
        self.open.push(Open {
            tag: tag.to_owned(),
            style,
            align,
            hidden,
            pre,
            quote,
        });
    }

    pub fn end(&mut self, tag: &str) {
        let Some(i) = self.open.iter().rposition(|o| o.tag == tag) else {
            return;
        };
        if self.open[i..].iter().any(|o| is_block(&o.tag)) {
            self.flush();
        }
        for o in self.open.drain(i..).collect::<Vec<_>>().iter().rev() {
            match o.tag.as_str() {
                "ul" | "ol" => {
                    self.lists.pop();
                    self.marker = None;
                }
                "li" => self.marker = None,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.level = 0,
                "title" => {
                    self.level = 0;
                    self.in_title = false;
                }
                "td" | "th" if !o.hidden => {
                    if let Some(t) = &mut self.table
                        && t.depth == 0
                        && t.cell
                    {
                        t.cell = false;
                        let cell = Para {
                            pieces: std::mem::take(&mut self.pieces),
                            align: o.align,
                            ..Para::default()
                        };
                        if let Some(row) = t.rows.last_mut() {
                            row.cells.push(cell);
                        }
                    }
                }
                "table" if !o.hidden => match &mut self.table {
                    Some(t) if t.depth > 0 => t.depth -= 1,
                    _ => self.close_table(),
                },
                _ => {}
            }
        }
    }

    fn close_table(&mut self) {
        let Some(mut table) = self.table.take() else {
            return;
        };
        table.rows.retain(|r| !r.cells.is_empty());
        if table.rows.iter().all(|r| r.cells.len() == 1) {
            // One column is a layout frame, not data.
            for row in table.rows {
                self.blocks.extend(row.cells.into_iter().map(Block::Para));
            }
        } else if !table.rows.is_empty() {
            self.blocks.push(Block::Table(table.rows));
        }
    }

    pub fn text(&mut self, raw: &str) {
        if self.in_title {
            self.title.push_str(raw);
            return;
        }
        let (hidden, pre) = self
            .open
            .last()
            .map_or((false, false), |o| (o.hidden, o.pre));
        let between = self.table.as_ref().is_some_and(|t| t.depth == 0 && !t.cell);
        if hidden || between || self.open.iter().any(|o| o.tag == "head") {
            return;
        }
        let style = self.style();
        if pre {
            self.pieces.push(Piece::Text(raw.to_owned(), style));
            return;
        }
        let ends_blank = match self
            .pieces
            .iter()
            .rev()
            .find(|p| !matches!(p, Piece::Anchor(_)))
        {
            Some(Piece::Text(t, _)) => t.ends_with(char::is_whitespace),
            Some(Piece::Picture(_)) => false,
            _ => true,
        };
        let text = collapse(raw, ends_blank);
        if !text.is_empty() {
            self.pieces.push(Piece::Text(text, style));
        }
    }

    fn picture(&mut self, src: &str, alt: &str) {
        let loaded = data_uri(src)
            .or_else(|| (self.find)(src))
            .and_then(|bytes| Picture::load(&bytes).ok());
        match loaded {
            Some(p) => {
                let has_text = self
                    .pieces
                    .iter()
                    .any(|p| matches!(p, Piece::Text(t, _) if !t.trim().is_empty()));
                if self.table.is_some() || p.height <= 26.0 || p.height <= 52.0 && has_text {
                    self.pieces.push(Piece::Picture(p));
                } else {
                    self.flush();
                    self.push(Block::Picture(p));
                }
            }
            None => {
                if is_local_image_ref(src) {
                    self.skipped_local_images += 1;
                }
                if !alt.trim().is_empty() {
                    let style = Style {
                        italic: true,
                        ..self.style()
                    };
                    self.pieces
                        .push(Piece::Text(format!("[{}]", alt.trim()), style));
                }
            }
        }
    }

    fn push(&mut self, block: Block) {
        if self.table.is_none() {
            self.blocks.push(block);
        }
    }

    fn flush(&mut self) {
        if self.table.is_some() {
            // Paragraphs inside a cell become lines of the cell.
            if self
                .pieces
                .iter()
                .any(|p| matches!(p, Piece::Text(t, _) if !t.trim().is_empty()))
                && !matches!(self.pieces.last(), Some(Piece::Break))
            {
                self.pieces.push(Piece::Break);
            }
            return;
        }
        let pieces = std::mem::take(&mut self.pieces);
        let (align, quote, pre) = self
            .open
            .last()
            .map_or((Align::Start, 0, false), |o| (o.align, o.quote, o.pre));
        if pre {
            let mut code = String::new();
            for p in pieces {
                match p {
                    Piece::Text(t, _) => code.push_str(&t),
                    Piece::Break => code.push('\n'),
                    Piece::Anchor(a) => self.blocks.push(Block::Anchor(a)),
                    Piece::Picture(_) => {}
                }
            }
            if !code.trim().is_empty() {
                let code = code.strip_prefix('\n').unwrap_or(&code).to_owned();
                self.blocks.push(Block::Code(code));
            }
            return;
        }
        let mut para = Para {
            pieces,
            level: self.level,
            align,
            quote,
            indent: 1.4 * self.lists.len().saturating_sub(1) as f32,
            marker: None,
        };
        if para.is_blank() {
            for p in para.pieces {
                if let Piece::Anchor(a) = p {
                    self.blocks.push(Block::Anchor(a));
                }
            }
            return;
        }
        if !self.lists.is_empty() {
            para.marker = self.marker.take();
            if para.marker.is_none() {
                para.indent += 1.4;
            }
        }
        self.blocks.push(Block::Para(para));
    }

    pub fn finish(&mut self) {
        if let Some(open) = self.open.first().map(|o| o.tag.clone()) {
            self.end(&open);
        }
        self.flush();
        self.open.clear();
        self.lists.clear();
        self.close_table();
        self.flush();
    }
}

/// HTML white space, with line breaks between Chinese characters removed.
fn collapse(raw: &str, mut blank: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, ' ' | '\n' | '\r' | '\t' | '\u{c}') {
            let mut newline = c == '\n';
            while let Some(n) = chars.next_if(|n| matches!(n, ' ' | '\n' | '\r' | '\t' | '\u{c}')) {
                newline |= n == '\n';
            }
            let joined = newline
                && out.chars().next_back().is_some_and(is_cjk)
                && chars.peek().copied().is_some_and(is_cjk);
            if !blank && !joined {
                out.push(' ');
                blank = true;
            }
        } else {
            out.push(c);
            blank = false;
        }
    }
    out
}

fn is_local_image_ref(src: &str) -> bool {
    let trimmed = src.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return false;
    }
    if let Some((scheme, rest)) = trimmed.split_once(':') {
        if scheme.eq_ignore_ascii_case("file") {
            return true;
        }
        let is_windows_drive = scheme.len() == 1
            && scheme.as_bytes()[0].is_ascii_alphabetic()
            && (rest.starts_with('/') || rest.starts_with('\\'));
        if !is_windows_drive {
            return false;
        }
    }
    true
}

fn data_uri(src: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let (head, body) = src.strip_prefix("data:")?.split_once(',')?;
    if head.ends_with(";base64") {
        let body: String = body.split_whitespace().collect();
        base64::engine::general_purpose::STANDARD.decode(body).ok()
    } else {
        Some(percent_decode(body).into_bytes())
    }
}

pub(super) fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = raw.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Only addresses that the reader may open. Everything else stays plain text.
pub(super) fn web_link(href: &str) -> Option<Arc<str>> {
    let ok = ["http://", "https://", "mailto:"].iter().any(|p| {
        href.get(..p.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(p))
    });
    ok.then(|| href.trim().into())
}

fn page_link(href: &str) -> Option<Arc<str>> {
    match href.strip_prefix('#') {
        Some(id) if !id.is_empty() => Some(format!("#{}", percent_decode(id)).into()),
        _ => web_link(href),
    }
}

pub(super) fn html(source: &str, find: Finder<'_>) -> Book {
    let mut sheet = Sheet::default();
    let lower = source.to_ascii_lowercase();
    let mut from = 0;
    while let Some(open) = lower[from..].find("<style").map(|i| from + i) {
        let Some(start) = lower[open..].find('>').map(|i| open + i + 1) else {
            break;
        };
        let Some(end) = lower[start..].find("</style").map(|i| start + i) else {
            break;
        };
        sheet.add(&source[start..end]);
        from = end;
    }
    let mut reader = Reader::new(find, &sheet, &page_link, &|id| id.into(), false);
    reader.html(source, false);
    Book {
        title: Some(
            reader
                .title
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        blocks: reader.blocks,
        skipped_local_images: reader.skipped_local_images,
        ..Book::default()
    }
}

pub(super) fn fiction_book(source: &str, find: Finder<'_>) -> Book {
    let sheet = Sheet::default();
    let mut reader = Reader::new(find, &sheet, &page_link, &|id| id.into(), true);
    reader.html(source, true);
    Book {
        blocks: reader.blocks,
        novel: true,
        ..Book::default()
    }
}

pub(super) fn markdown(source: &str, find: Finder<'_>) -> Book {
    use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
    // Front matter is data about the file, not part of the text.
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_HEADING_ATTRIBUTES;
    // Render through the same reader as HTML so that raw HTML in Markdown also works.
    let sheet = Sheet::default();
    let mut r = Reader::new(find, &sheet, &page_link, &|id| id.into(), true);
    let none = |_: &str| None;
    let mut slugs: HashMap<String, usize> = HashMap::new();
    let mut heading: Option<(u8, String)> = None;
    let mut heading_at = 0;
    let mut meta = false;
    let mut head_row = false;
    let mut columns = Vec::new();
    let mut column = 0;
    let mut picture: Option<(String, String)> = None;
    let level = |l: HeadingLevel| l as u8;
    for event in Parser::new_ext(source, options) {
        if r.blocks.len() > MAX_BLOCKS {
            break;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => r.start("p", &none),
                Tag::Heading { level: l, id, .. } => {
                    r.start(&format!("h{}", level(l)), &none);
                    if let Some(id) = id {
                        r.pieces.push(Piece::Anchor((*id).into()));
                    }
                    heading = Some((level(l), String::new()));
                    heading_at = r.pieces.len();
                }
                Tag::BlockQuote(_) => r.start("blockquote", &none),
                Tag::CodeBlock(_) => r.start("pre", &none),
                Tag::List(first) => {
                    let first = first.map(|n| n.to_string());
                    let tag = if first.is_some() { "ol" } else { "ul" };
                    r.start(tag, &|k| {
                        if k == "start" { first.as_deref() } else { None }
                    });
                }
                Tag::Item => r.start("li", &none),
                Tag::FootnoteDefinition(name) => {
                    r.start("p", &none);
                    r.pieces.push(Piece::Anchor(format!("fn-{name}").into()));
                    r.pieces
                        .push(Piece::Text(format!("[{name}] "), Style::default()));
                }
                Tag::Table(sides) => {
                    columns = sides;
                    r.start("table", &none);
                }
                Tag::TableHead => {
                    head_row = true;
                    column = 0;
                    r.start("tr", &none);
                }
                Tag::TableRow => {
                    column = 0;
                    r.start("tr", &none);
                }
                Tag::TableCell => {
                    use pulldown_cmark::Alignment as A;
                    let side = columns.get(column).and_then(|a| match a {
                        A::Center => Some("center"),
                        A::Right => Some("right"),
                        _ => None,
                    });
                    column += 1;
                    r.start(if head_row { "th" } else { "td" }, &|k| {
                        side.filter(|_| k == "align")
                    });
                }
                Tag::Emphasis => r.start("em", &none),
                Tag::Strong => r.start("strong", &none),
                Tag::Strikethrough => r.start("del", &none),
                Tag::Link { dest_url, .. } => {
                    r.start("a", &|k| (k == "href").then_some(&*dest_url));
                }
                Tag::Image { dest_url, .. } => {
                    picture = Some((dest_url.into_string(), String::new()));
                }
                Tag::MetadataBlock(_) => meta = true,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::FootnoteDefinition => r.end("p"),
                TagEnd::Heading(l) => {
                    if let Some((_, text)) = heading.take() {
                        // The same slugs as GitHub, so that tables of contents keep working.
                        let mut slug: String = text
                            .to_lowercase()
                            .chars()
                            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                            .map(|c| if c == ' ' { '-' } else { c })
                            .collect();
                        let seen = slugs.entry(slug.clone()).or_default();
                        *seen += 1;
                        if *seen > 1 {
                            slug = format!("{slug}-{}", *seen - 1);
                        }
                        let at = heading_at.min(r.pieces.len());
                        r.pieces.insert(at, Piece::Anchor(slug.into()));
                    }
                    r.end(&format!("h{}", level(l)));
                }
                TagEnd::BlockQuote(_) => r.end("blockquote"),
                TagEnd::CodeBlock => r.end("pre"),
                TagEnd::List(ordered) => r.end(if ordered { "ol" } else { "ul" }),
                TagEnd::Item => r.end("li"),
                TagEnd::Table => r.end("table"),
                TagEnd::TableHead => {
                    r.end("tr");
                    head_row = false;
                }
                TagEnd::TableRow => r.end("tr"),
                TagEnd::TableCell => r.end(if head_row { "th" } else { "td" }),
                TagEnd::Emphasis => r.end("em"),
                TagEnd::Strong => r.end("strong"),
                TagEnd::Strikethrough => r.end("del"),
                TagEnd::Link => r.end("a"),
                TagEnd::Image => {
                    if let Some((src, alt)) = picture.take() {
                        r.picture(&src, &alt);
                    }
                }
                TagEnd::MetadataBlock(_) => meta = false,
                _ => {}
            },
            Event::Text(_) if meta => {}
            Event::Text(t) => {
                if let Some((_, alt)) = &mut picture {
                    alt.push_str(&t);
                } else {
                    if let Some((_, h)) = &mut heading {
                        h.push_str(&t);
                    }
                    r.text(&t);
                }
            }
            Event::Code(t) => {
                if let Some((_, h)) = &mut heading {
                    h.push_str(&t);
                }
                r.start("code", &none);
                r.text(&t);
                r.end("code");
            }
            Event::InlineMath(t) => {
                if let Some((_, h)) = &mut heading {
                    h.push_str(&t);
                }
                r.pieces.extend(super::math::set(&t));
            }
            Event::DisplayMath(t) => {
                r.start("center", &none);
                r.pieces.extend(super::math::set(&t));
                r.end("center");
            }
            Event::SoftBreak => r.text("\n"),
            Event::HardBreak => r.start("br", &none),
            Event::Rule => r.start("hr", &none),
            Event::TaskListMarker(done) => {
                r.marker = Some(if done { "✓" } else { "□" }.to_owned());
            }
            Event::FootnoteReference(name) => {
                let to = format!("#fn-{name}");
                r.start("sup", &none);
                r.start("a", &|k| (k == "href").then_some(&*to));
                r.text(&format!("[{name}]"));
                r.end("a");
                r.end("sup");
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                inline_html(&mut r, &h);
            }
        }
    }
    r.finish();
    let title = r.blocks.iter().find_map(|b| match b {
        Block::Para(p) if p.level == 1 => Some(p.plain()),
        _ => None,
    });
    Book {
        title,
        blocks: r.blocks,
        skipped_local_images: r.skipped_local_images,
        ..Book::default()
    }
}

/// Raw HTML arrives in fragments, so the reader keeps its state between them.
fn inline_html(r: &mut Reader<'_>, html: &str) {
    for token in Tokenizer::new(html) {
        let Ok(token) = token;
        match token {
            Token::StartTag(t) => {
                let attrs: HashMap<String, String> = t
                    .attributes
                    .iter()
                    .map(|(k, v)| {
                        (
                            String::from_utf8_lossy(k).into_owned(),
                            String::from_utf8_lossy(v).into_owned(),
                        )
                    })
                    .collect();
                r.start(&String::from_utf8_lossy(&t.name), &|k| {
                    attrs.get(k).map(String::as_str)
                });
            }
            Token::EndTag(t) => r.end(&String::from_utf8_lossy(&t.name)),
            Token::String(s) => r.text(&String::from_utf8_lossy(&s)),
            _ => {}
        }
    }
}

/// `第十二章 …`, `Chapter 3`, `序章` and similar lines of a plain-text novel.
fn chapter(line: &str) -> Option<u8> {
    let t = line.trim();
    let count = t.chars().count();
    if count == 0 || count > 40 || t.ends_with(['。', '，', '；', '”', ',', ';']) {
        return None;
    }
    if let Some(rest) = t.strip_prefix('第') {
        let n = rest
            .chars()
            .take_while(|c| "零〇一二三四五六七八九十百千两0123456789 ".contains(*c))
            .count();
        let unit = rest.chars().nth(n)?;
        let next = rest.chars().nth(n + 1);
        let clear = next.is_none_or(|c| !is_cjk(c) || "：、（《".contains(c)) || count <= 22;
        return match unit {
            '卷' | '部' | '篇' if n > 0 && clear => Some(1),
            '章' | '回' | '节' | '集' | '幕' | '话' if n > 0 && clear => Some(2),
            _ => None,
        };
    }
    let lower = t.to_lowercase();
    for (word, level) in [("part ", 1), ("chapter ", 2), ("book ", 1)] {
        if let Some(rest) = lower.strip_prefix(word) {
            let first = rest.split([' ', '.', ':', '—']).next().unwrap_or_default();
            let number = first
                .chars()
                .all(|c| c.is_ascii_digit() || "ivxlc".contains(c));
            return (!first.is_empty() && number).then_some(level);
        }
    }
    let whole = [
        "序", "序章", "序言", "前言", "楔子", "引子", "尾声", "后记", "番外", "终章", "自序",
    ];
    (whole.contains(&t) || ["prologue", "epilogue", "preface"].contains(&lower.as_str()))
        .then_some(2)
}

pub(super) fn plain(source: &str) -> Book {
    let lines: Vec<&str> = source.lines().collect();
    let long = lines
        .iter()
        .filter(|l| l.trim().chars().count() > 45)
        .count();
    let filled = lines.iter().filter(|l| !l.trim().is_empty()).count().max(1);
    let widest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    // Hard-wrapped text has many similar lines and blank lines between paragraphs.
    let wrapped = widest <= 100 && long * 10 >= filled * 4 && filled < lines.len();
    let mut blocks = Vec::new();
    let mut open = String::new();
    let close = |open: &mut String, blocks: &mut Vec<Block>| {
        if !open.trim().is_empty() {
            blocks.push(Block::Para(Para::text(std::mem::take(open), 0)));
        }
        open.clear();
    };
    let mut chapters = 0;
    for line in lines {
        let t = line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() {
            close(&mut open, &mut blocks);
        } else if let Some(level) = chapter(t) {
            close(&mut open, &mut blocks);
            // Volumes and chapters start on a new page, as they do in print.
            if chapters > 0 && !matches!(blocks.last(), Some(Block::Para(p)) if p.level > 0) {
                blocks.push(Block::PageBreak);
            }
            chapters += 1;
            blocks.push(Block::Para(Para::text(t, level)));
        } else if wrapped {
            let joined = open.chars().next_back().is_some_and(is_cjk)
                && t.chars().next().is_some_and(is_cjk);
            if !open.is_empty() && !joined {
                open.push(' ');
            }
            open.push_str(t);
        } else {
            close(&mut open, &mut blocks);
            blocks.push(Block::Para(Para::text(t, 0)));
        }
    }
    close(&mut open, &mut blocks);
    // A short first line above the chapters is the name of the book.
    let mut title = None;
    if chapters > 0
        && let Some(Block::Para(p)) = blocks.first_mut()
        && p.level == 0
        && p.plain().chars().count() <= 24
        && !p.plain().ends_with(['。', '.', '！', '？', '”', '：', ':'])
    {
        p.level = 1;
        p.align = Align::Center;
        title = Some(p.plain());
    }
    Book {
        title,
        blocks,
        novel: true,
        ..Book::default()
    }
}

pub(super) fn code(source: &str) -> Book {
    Book {
        blocks: vec![Block::Code(source.to_owned())],
        code_pages: true,
        ..Book::default()
    }
}

/// The separator that the first record uses most, not counting quoted text.
fn separator(source: &str) -> char {
    let mut counts = [(',', 0), (';', 0), ('\t', 0)];
    let mut quoted = false;
    for c in source.chars() {
        match c {
            // A doubled quote inside quoted text switches twice, which changes nothing.
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            c if !quoted => {
                for (mark, n) in &mut counts {
                    *n += u32::from(*mark == c);
                }
            }
            _ => {}
        }
    }
    let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(0);
    counts
        .iter()
        .find(|(_, n)| *n == most)
        .map_or(',', |(mark, _)| *mark)
}

pub(super) fn csv(source: &str, tabs: bool) -> Book {
    let comma = if tabs { '\t' } else { separator(source) };
    let mut rows: Vec<Row> = Vec::new();
    let mut cells: Vec<Para> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = source.chars().peekable();
    let end_row = |cells: &mut Vec<Para>, rows: &mut Vec<Row>| {
        if !cells.iter().all(Para::is_blank) {
            rows.push(Row {
                header: rows.is_empty(),
                cells: std::mem::take(cells),
            });
        }
        cells.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted || cell.is_empty() => quoted = !quoted,
            '\n' if !quoted => {
                cells.push(Para::text(std::mem::take(&mut cell), 0));
                end_row(&mut cells, &mut rows);
                if rows.len() >= MAX_BLOCKS {
                    break;
                }
            }
            '\r' => {}
            '\n' => cell.push(' '),
            c if c == comma && !quoted => cells.push(Para::text(std::mem::take(&mut cell), 0)),
            c => cell.push(c),
        }
    }
    cells.push(Para::text(cell, 0));
    end_row(&mut cells, &mut rows);
    Book {
        blocks: vec![Block::Table(rows)],
        wide_table: true,
        ..Book::default()
    }
}
