//! EPUB, Word and comic archives. All three are ZIP files of parts.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use roxmltree::{Document as Xml, Node, ParsingOptions};
use zip::ZipArchive;

use super::markup::{Reader, Sheet, percent_decode, web_link};
use super::picture::Picture;
use super::typeset::{Align, Block, Book, Para, Piece, Row, Style};
use crate::error::{ImportErrorKind, Result, YejianError};

const MAX_PART: u64 = 160 << 20;
const MAX_TOTAL: u64 = 1 << 30;
const MAX_PARTS: usize = 40_000;

/// Reads parts by name and refuses archives that unpack to an unreasonable size.
pub(super) struct Parts<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    /// Lower-case path to the stored name. Books often disagree with themselves on case.
    names: HashMap<String, String>,
    /// Lower-case paths of parts rejected for exceeding limits or failing to decompress,
    /// mapped to the bytes charged so repeated references fail fast without re-decompressing.
    rejected: HashMap<String, u64>,
    max_part: u64,
    left: u64,
    exhausted: bool,
}

const BUDGET_EXCEEDED: &str = "archive exceeds decompression limit";

fn bad(kind: ImportErrorKind, detail: impl std::fmt::Display) -> YejianError {
    YejianError::import_with_detail(kind, detail.to_string())
}

impl<'a> Parts<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        Self::open_with_limits(bytes, MAX_PART, MAX_TOTAL)
    }

    pub(super) fn open_with_limits(bytes: &'a [u8], max_part: u64, max_total: u64) -> Result<Self> {
        let zip = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| bad(ImportErrorKind::InvalidArchive, e))?;
        if zip.len() > MAX_PARTS {
            return Err(bad(
                ImportErrorKind::ArchiveEntryLimit,
                format!("{} entries (max {MAX_PARTS})", zip.len()),
            ));
        }
        let names = zip
            .file_names()
            .flatten()
            .map(|n| (n.replace('\\', "/").to_lowercase(), n.into_owned()))
            .collect();
        Ok(Self {
            zip,
            names,
            rejected: HashMap::new(),
            max_part,
            left: max_total,
            exhausted: false,
        })
    }

    #[cfg(test)]
    pub(super) fn left(&self) -> u64 {
        self.left
    }

    fn check_budget(&self) -> Result<()> {
        if self.exhausted {
            Err(bad(ImportErrorKind::ArchiveSizeLimit, BUDGET_EXCEEDED))
        } else {
            Ok(())
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.names
            .contains_key(&name.replace('\\', "/").to_lowercase())
    }

    pub fn list(&self) -> Vec<String> {
        self.names.values().cloned().collect()
    }

    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        if self.exhausted || self.left == 0 {
            self.exhausted = true;
            return Err(bad(ImportErrorKind::ArchiveSizeLimit, BUDGET_EXCEEDED));
        }
        let key = name.replace('\\', "/").to_lowercase();
        if let Some(&cost) = self.rejected.get(&key) {
            self.left = self.left.saturating_sub(cost);
            if self.left == 0 {
                self.exhausted = true;
                return Err(bad(ImportErrorKind::ArchiveSizeLimit, BUDGET_EXCEEDED));
            }
            return Ok(None);
        }
        let Some(stored) = self.names.get(&key) else {
            return Ok(None);
        };
        let Ok(file) = self.zip.by_name(stored) else {
            return Ok(None);
        };
        let limit = self.max_part.min(self.left);
        let mut out = Vec::new();
        // Count real bytes. The size in the header can lie.
        let read_res = file.take(limit + 1).read_to_end(&mut out);
        self.left = self.left.saturating_sub(out.len() as u64);
        if read_res.is_err() || out.len() as u64 > limit {
            self.rejected.insert(key, out.len() as u64);
            if self.left == 0 {
                self.exhausted = true;
                return Err(bad(ImportErrorKind::ArchiveSizeLimit, BUDGET_EXCEEDED));
            }
            return Ok(None);
        }
        Ok(Some(out))
    }

    fn text(&mut self, name: &str) -> Result<Option<String>> {
        Ok(self.read(name)?.map(|b| super::decode_text(&b)))
    }
}

fn xml(text: &str) -> Result<Xml<'_>> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    Xml::parse_with_options(text, options).map_err(|e| bad(ImportErrorKind::MalformedXml, e))
}

/// Resolve `href` against the folder of `from`, inside the archive.
fn resolve(from: &str, href: &str) -> String {
    let href = percent_decode(href);
    let mut path: Vec<&str> = if href.starts_with('/') {
        Vec::new()
    } else {
        from.rsplit_once('/')
            .map_or(Vec::new(), |(dir, _)| dir.split('/').collect())
    };
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            p => path.push(p),
        }
    }
    path.join("/")
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.tag_name().name() == name)
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name)
        .map(|a| a.value())
}

pub(super) fn epub(bytes: &[u8]) -> Result<Book> {
    epub_parts(Parts::open(bytes)?)
}

pub(super) fn epub_parts(mut parts: Parts<'_>) -> Result<Book> {
    if let Some(rights) = parts.text("META-INF/encryption.xml")? {
        let locked = xml(&rights).is_ok_and(|doc| {
            doc.descendants()
                .filter(|n| n.tag_name().name() == "EncryptionMethod")
                .filter_map(|n| attr(n, "Algorithm"))
                .any(|a| {
                    !a.contains("idpf.org/2008/embedding") && !a.contains("adobe.com/pdf/enc#RC")
                })
        });
        if locked {
            return Err(YejianError::ProtectedBook);
        }
    }
    let container = parts
        .text("META-INF/container.xml")?
        .ok_or_else(|| bad(ImportErrorKind::MissingArchiveStructure, "META-INF/container.xml"))?;
    let root = xml(&container)?
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| attr(n, "full-path"))
        .map(percent_decode)
        .ok_or_else(|| bad(ImportErrorKind::MissingArchiveStructure, "rootfile"))?;
    let opf = parts
        .text(&root)?
        .ok_or_else(|| bad(ImportErrorKind::MissingArchiveStructure, &root))?;
    let opf = xml(&opf)?;
    let meta = |name: &str| {
        opf.descendants()
            .find(|n| n.tag_name().name() == name && n.text().is_some_and(|t| !t.trim().is_empty()))
            .and_then(|n| n.text())
            .map(|t| t.trim().to_owned())
    };
    struct Item {
        path: String,
        kind: String,
        nav: bool,
    }
    let items: HashMap<&str, Item> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "item")
        .filter_map(|n| {
            let item = Item {
                path: resolve(&root, attr(n, "href")?),
                kind: attr(n, "media-type").unwrap_or_default().to_owned(),
                nav: attr(n, "properties").is_some_and(|p| p.split(' ').any(|p| p == "nav")),
            };
            Some((attr(n, "id")?, item))
        })
        .collect();
    let spine: Vec<&Item> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "itemref")
        .filter_map(|n| items.get(attr(n, "idref")?))
        .collect();

    let mut book = Book {
        title: meta("title"),
        author: meta("creator"),
        novel: true,
        ..Book::default()
    };
    let mut sheet = Sheet::default();
    let mut sheets: Vec<&Item> = items.values().filter(|i| i.kind == "text/css").collect();
    sheets.sort_by(|a, b| a.path.cmp(&b.path));
    for item in sheets {
        if let Some(css) = parts.text(&item.path)? {
            sheet.add(&css);
        }
    }
    let shared = std::cell::RefCell::new(&mut parts);
    let read = |path: &str| shared.borrow_mut().read(path);
    for item in &spine {
        let Some(bytes) = read(&item.path)? else {
            continue;
        };
        book.blocks.push(Block::PageBreak);
        book.blocks
            .push(Block::Anchor(item.path.to_lowercase().into()));
        if item.kind.starts_with("image/") {
            if let Ok(p) = Picture::load(&bytes) {
                book.blocks.push(Block::Picture(p));
            }
            continue;
        }
        let source = super::decode_text(&bytes);
        let find = |src: &str| {
            read(&resolve(&item.path, src.split('#').next()?))
                .ok()
                .flatten()
        };
        let link = |href: &str| {
            web_link(href).or_else(|| {
                let (file, id) = href.split_once('#').unwrap_or((href, ""));
                if file.contains("://") {
                    return None;
                }
                let file = if file.is_empty() {
                    item.path.clone()
                } else {
                    resolve(&item.path, file)
                };
                let id = percent_decode(id);
                let to = file.to_lowercase();
                Some(if id.is_empty() {
                    format!("#{to}").into()
                } else {
                    format!("#{to}#{id}").into()
                })
            })
        };
        let anchor = |id: &str| format!("{}#{id}", item.path.to_lowercase()).into();
        let mut reader = Reader::new(&find, &sheet, &link, &anchor, true);
        reader.html(&source, true);
        shared.borrow().check_budget()?;
        book.blocks.append(&mut reader.blocks);
    }

    let ncx = opf
        .descendants()
        .find(|n| n.tag_name().name() == "spine")
        .and_then(|n| attr(n, "toc"))
        .and_then(|id| items.get(id))
        .or_else(|| {
            items
                .values()
                .find(|i| i.kind == "application/x-dtbncx+xml")
        });
    for item in items.values().filter(|i| i.nav).chain(ncx) {
        if let Some(source) = read(&item.path)?.map(|b| super::decode_text(&b)) {
            book.toc = contents(&source, &item.path);
            if !book.toc.is_empty() {
                break;
            }
        }
    }
    let text = |b: &Block| !matches!(b, Block::PageBreak | Block::Anchor(_));
    if !book.blocks.iter().any(text) {
        return Err(YejianError::import(ImportErrorKind::EmptyBook));
    }
    Ok(book)
}

/// EPUB 3 `nav` lists and EPUB 2 NCX maps, both as (level, title, anchor).
fn contents(source: &str, path: &str) -> Vec<(u8, String, Arc<str>)> {
    use html5gum::{Token, Tokenizer};
    let mut out: Vec<(u8, String, Arc<str>)> = Vec::new();
    let to = |href: &str| -> Arc<str> {
        let (file, id) = href.split_once('#').unwrap_or((href, ""));
        let file = resolve(path, file).to_lowercase();
        if id.is_empty() {
            file.into()
        } else {
            format!("{file}#{}", percent_decode(id)).into()
        }
    };
    let (mut depth, mut nav, mut label) = (0_u8, None::<bool>, None::<String>);
    let mut href = String::new();
    let mut title = String::new();
    for token in Tokenizer::new(source) {
        let Ok(token) = token;
        match token {
            Token::StartTag(t) => {
                let name = String::from_utf8_lossy(&t.name).into_owned();
                let get = |k: &str| {
                    t.attributes
                        .get(k.as_bytes())
                        .map(|v| String::from_utf8_lossy(v).into_owned())
                };
                match name.as_str() {
                    "nav" => {
                        nav =
                            Some(get("epub:type").is_none_or(|k| k.split(' ').any(|k| k == "toc")));
                    }
                    "ol" | "navpoint" => depth = depth.saturating_add(1),
                    "a" => {
                        href = get("href").unwrap_or_default();
                        label = Some(String::new());
                    }
                    "navlabel" => label = Some(String::new()),
                    "content" if depth > 0 => {
                        if let Some(src) = get("src") {
                            out.push((depth.min(6), title.trim().to_owned(), to(&src)));
                        }
                    }
                    _ => {}
                }
            }
            Token::EndTag(t) => match &t.name[..] {
                b"nav" => nav = Some(false),
                b"ol" | b"navpoint" => depth = depth.saturating_sub(1),
                b"navlabel" => title = label.take().unwrap_or_default(),
                b"a" => {
                    let text = label.take().unwrap_or_default();
                    if nav == Some(true) && depth > 0 && !href.is_empty() {
                        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        out.push((depth.min(6), text, to(&href)));
                    }
                }
                _ => {}
            },
            Token::String(s) => {
                if let Some(l) = &mut label {
                    l.push_str(&String::from_utf8_lossy(&s));
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct Numbering {
    /// (list, level) to number format.
    formats: HashMap<(String, u8), String>,
    counts: HashMap<(String, u8), u32>,
}

struct Word<'p, 'a> {
    parts: &'p mut Parts<'a>,
    targets: HashMap<String, String>,
    /// Paragraph style to heading level.
    levels: HashMap<String, u8>,
    lists: Numbering,
    notes: Vec<String>,
}

fn on(props: Option<Node<'_, '_>>, name: &str) -> bool {
    props
        .and_then(|p| child(p, name))
        .is_some_and(|n| !matches!(attr(n, "val"), Some("0" | "false" | "none" | "off")))
}

pub(super) fn docx(bytes: &[u8]) -> Result<Book> {
    docx_parts(Parts::open(bytes)?)
}

pub(super) fn docx_parts(mut parts: Parts<'_>) -> Result<Book> {
    let source = parts
        .text("word/document.xml")?
        .ok_or_else(|| bad(ImportErrorKind::MissingArchiveStructure, "word/document.xml"))?;
    let mut word = Word {
        targets: HashMap::new(),
        levels: HashMap::new(),
        lists: Numbering::default(),
        notes: Vec::new(),
        parts: &mut parts,
    };
    if let Some(rels) = word.parts.text("word/_rels/document.xml.rels")?
        && let Ok(doc) = xml(&rels)
    {
        for n in doc
            .descendants()
            .filter(|n| n.has_tag_name_local("Relationship"))
        {
            if let (Some(id), Some(to)) = (attr(n, "Id"), attr(n, "Target")) {
                word.targets.insert(id.to_owned(), to.to_owned());
            }
        }
    }
    if let Some(styles) = word.parts.text("word/styles.xml")?
        && let Ok(doc) = xml(&styles)
    {
        for n in doc.descendants().filter(|n| n.has_tag_name_local("style")) {
            let Some(id) = attr(n, "styleId") else {
                continue;
            };
            let name = child(n, "name")
                .and_then(|n| attr(n, "val"))
                .unwrap_or_default()
                .to_lowercase();
            let outline = child(n, "pPr")
                .and_then(|p| child(p, "outlineLvl"))
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse::<u8>().ok())
                .filter(|v| *v < 6)
                .map(|v| v + 1);
            let level = match name.as_str() {
                "title" => Some(1),
                "subtitle" => Some(3),
                n => n
                    .strip_prefix("heading ")
                    .and_then(|v| v.parse::<u8>().ok())
                    .map(|v| v.min(6))
                    .or(outline),
            };
            if let Some(level) = level {
                word.levels.insert(id.to_owned(), level);
            }
        }
    }
    if let Some(numbering) = word.parts.text("word/numbering.xml")?
        && let Ok(doc) = xml(&numbering)
    {
        let mut shapes: HashMap<&str, Vec<(u8, String)>> = HashMap::new();
        for n in doc
            .descendants()
            .filter(|n| n.has_tag_name_local("abstractNum"))
        {
            let levels = n
                .children()
                .filter(|c| c.has_tag_name_local("lvl"))
                .filter_map(|c| {
                    let format = attr(child(c, "numFmt")?, "val")?.to_owned();
                    Some((attr(c, "ilvl")?.parse().ok()?, format))
                })
                .collect();
            shapes.insert(attr(n, "abstractNumId").unwrap_or_default(), levels);
        }
        for n in doc.descendants().filter(|n| n.has_tag_name_local("num")) {
            let of = child(n, "abstractNumId").and_then(|c| attr(c, "val"));
            if let (Some(id), Some(levels)) = (attr(n, "numId"), of.and_then(|o| shapes.get(o))) {
                for (level, format) in levels {
                    word.lists
                        .formats
                        .insert((id.to_owned(), *level), format.clone());
                }
            }
        }
    }
    let doc = xml(&source)?;
    let mut book = Book::default();
    if let Some(core) = word.parts.text("docProps/core.xml")?
        && let Ok(doc) = xml(&core)
    {
        let get = |name: &str| {
            doc.descendants()
                .find(|n| n.has_tag_name_local(name))
                .and_then(|n| n.text())
                .map(str::to_owned)
        };
        book.title = get("title");
        book.author = get("creator");
    }
    let body = doc
        .descendants()
        .find(|n| n.has_tag_name_local("body"))
        .ok_or_else(|| bad(ImportErrorKind::MissingArchiveStructure, "word/document.xml: body"))?;
    word.body(body, &mut book.blocks, 0)?;
    if !word.notes.is_empty()
        && let Some(notes) = word.parts.text("word/footnotes.xml")?
        && let Ok(doc) = xml(&notes)
    {
        book.blocks.push(Block::Rule);
        for (i, id) in std::mem::take(&mut word.notes).iter().enumerate() {
            let note = doc
                .descendants()
                .find(|n| n.has_tag_name_local("footnote") && attr(*n, "id") == Some(id));
            let Some(note) = note else { continue };
            let text: String = note
                .descendants()
                .filter(|n| n.has_tag_name_local("t"))
                .filter_map(|n| n.text())
                .collect();
            book.blocks.push(Block::Para(Para {
                pieces: vec![
                    Piece::Anchor(format!("note-{id}").into()),
                    Piece::Text(format!("[{}] {}", i + 1, text.trim()), Style::default()),
                ],
                ..Para::default()
            }));
        }
    }
    Ok(book)
}

trait LocalName {
    fn has_tag_name_local(&self, name: &str) -> bool;
}

impl LocalName for Node<'_, '_> {
    fn has_tag_name_local(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
}

impl Word<'_, '_> {
    fn body(&mut self, node: Node<'_, '_>, out: &mut Vec<Block>, depth: u8) -> Result<()> {
        if depth > 24 {
            return Ok(());
        }
        for n in node.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "p" => self.para(n, out)?,
                "tbl" => self.table(n, out, depth)?,
                "sdt" | "sdtContent" | "ins" | "smartTag" | "customXml" => {
                    self.body(n, out, depth + 1)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn para(&mut self, node: Node<'_, '_>, out: &mut Vec<Block>) -> Result<()> {
        let props = child(node, "pPr");
        let val = |name: &str| {
            props
                .and_then(|p| child(p, name))
                .and_then(|n| attr(n, "val"))
        };
        let mut para = Para {
            level: val("pStyle")
                .and_then(|s| self.levels.get(s).copied())
                .or_else(|| {
                    val("outlineLvl")
                        .and_then(|v| v.parse::<u8>().ok())
                        .filter(|v| *v < 6)
                        .map(|v| v + 1)
                })
                .unwrap_or(0),
            align: match val("jc") {
                Some("center") => Align::Center,
                Some("right" | "end") => Align::End,
                _ => Align::Start,
            },
            ..Para::default()
        };
        if let Some(num) = props.and_then(|p| child(p, "numPr"))
            && para.level == 0
            && let Some(id) = child(num, "numId").and_then(|n| attr(n, "val"))
            && id != "0"
        {
            let level: u8 = child(num, "ilvl")
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let key = (id.to_owned(), level);
            let format = self.lists.formats.get(&key).cloned().unwrap_or_default();
            para.indent = 1.4 * level.min(8) as f32;
            para.marker = Some(
                if format == "bullet" || format.is_empty() || format == "none" {
                    ["•", "◦", "▪"][level as usize % 3].to_owned()
                } else {
                    // A new item restarts the deeper levels of its list.
                    self.lists
                        .counts
                        .retain(|(list, l), _| list != id || *l <= level);
                    let n = self.lists.counts.entry(key).or_default();
                    *n += 1;
                    number(*n, &format)
                },
            );
        }
        if props.is_some_and(|p| on(Some(p), "pageBreakBefore")) {
            out.push(Block::PageBreak);
        }
        self.runs(node, &Style::default(), &mut para, out, 0)?;
        flush(&mut para, out);
        Ok(())
    }

    fn runs(
        &mut self,
        node: Node<'_, '_>,
        base: &Style,
        para: &mut Para,
        out: &mut Vec<Block>,
        depth: u8,
    ) -> Result<()> {
        if depth > 24 {
            return Ok(());
        }
        for n in node.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "r" => {
                    let props = child(n, "rPr");
                    if on(props, "vanish") {
                        continue;
                    }
                    let mut style = base.clone();
                    style.bold |= on(props, "b");
                    style.italic |= on(props, "i");
                    style.underline |= on(props, "u") && style.link.is_none();
                    style.strike |= on(props, "strike");
                    style.script = match props
                        .and_then(|p| child(p, "vertAlign"))
                        .and_then(|n| attr(n, "val"))
                    {
                        Some("superscript") => 1,
                        Some("subscript") => -1,
                        _ => 0,
                    };
                    self.run(n, &style, para, out, depth + 1)?;
                }
                "hyperlink" => {
                    let to = attr(n, "id")
                        .and_then(|id| self.targets.get(id))
                        .and_then(|t| web_link(t))
                        .or_else(|| attr(n, "anchor").map(|a| format!("#{a}").into()));
                    let style = Style {
                        link: to,
                        ..base.clone()
                    };
                    self.runs(n, &style, para, out, depth + 1)?;
                }
                "bookmarkStart" => {
                    if let Some(name) = attr(n, "name") {
                        para.pieces.push(Piece::Anchor(name.into()));
                    }
                }
                "oMath" | "oMathPara" => {
                    let text: String = n
                        .descendants()
                        .filter(|t| t.has_tag_name_local("t"))
                        .filter_map(|t| t.text())
                        .collect();
                    let style = Style {
                        italic: true,
                        ..base.clone()
                    };
                    para.pieces.push(Piece::Text(text, style));
                }
                "ins" | "smartTag" | "sdt" | "sdtContent" | "fldSimple" | "dir" | "bdo" => {
                    self.runs(n, base, para, out, depth + 1)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn run(
        &mut self,
        node: Node<'_, '_>,
        style: &Style,
        para: &mut Para,
        out: &mut Vec<Block>,
        depth: u8,
    ) -> Result<()> {
        if depth > 24 {
            return Ok(());
        }
        for n in node.children().filter(Node::is_element) {
            let mut say = |text: &str| {
                para.pieces
                    .push(Piece::Text(text.to_owned(), style.clone()));
            };
            match n.tag_name().name() {
                "t" => say(n.text().unwrap_or_default()),
                "tab" => say("\u{2003}"),
                "noBreakHyphen" => say("\u{2011}"),
                "sym" => {
                    let code = attr(n, "char").and_then(|c| u32::from_str_radix(c, 16).ok());
                    // Symbol fonts use the private area above F000.
                    let c = code.map(|c| if c >= 0xf000 { c - 0xf000 } else { c });
                    if let Some(c) = c.and_then(char::from_u32) {
                        say(c.encode_utf8(&mut [0; 4]));
                    }
                }
                "br" | "cr" => {
                    if attr(n, "type") == Some("page") {
                        flush(para, out);
                        out.push(Block::PageBreak);
                    } else {
                        para.pieces.push(Piece::Break);
                    }
                }
                "footnoteReference" => {
                    if let Some(id) = attr(n, "id") {
                        self.notes.push(id.to_owned());
                        let mark = Style {
                            script: 1,
                            link: Some(format!("#note-{id}").into()),
                            ..Style::default()
                        };
                        let text = format!("[{}]", self.notes.len());
                        para.pieces.push(Piece::Text(text, mark));
                    }
                }
                "drawing" | "pict" | "object" => self.drawing(n, para, out)?,
                // The fallback repeats the choice for old readers.
                "AlternateContent" => {
                    if let Some(choice) = child(n, "Choice") {
                        self.run(choice, style, para, out, depth + 1)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn drawing(&mut self, node: Node<'_, '_>, para: &mut Para, out: &mut Vec<Block>) -> Result<()> {
        // Extents are in EMU: 9,525 to a CSS pixel.
        let extent = node
            .descendants()
            .find(|n| n.has_tag_name_local("extent"))
            .and_then(|n| {
                let get = |k| attr(n, k)?.parse::<f32>().ok().map(|v| v / 9525.0);
                Some((get("cx")?, get("cy")?))
            })
            .filter(|(w, h)| *w > 1.0 && *h > 1.0);
        for n in node.descendants() {
            let id = match n.tag_name().name() {
                "blip" => attr(n, "embed"),
                "imagedata" => attr(n, "id"),
                "txbxContent" => {
                    let mut inner = Vec::new();
                    self.body(n, &mut inner, 12)?;
                    flush(para, out);
                    out.append(&mut inner);
                    return Ok(());
                }
                _ => None,
            };
            let Some(target) = id.and_then(|id| self.targets.get(id)) else {
                continue;
            };
            let path = resolve("word/document.xml", target);
            let loaded = self
                .parts
                .read(&path)?
                .and_then(|bytes| Picture::load(&bytes).ok());
            let Some(mut picture) = loaded else {
                let style = Style {
                    italic: true,
                    ..Style::default()
                };
                para.pieces.push(Piece::Text("[图]".into(), style));
                continue;
            };
            if let Some((w, h)) = extent {
                picture.width = w;
                picture.height = h;
            }
            if picture.height <= 40.0 {
                para.pieces.push(Piece::Picture(picture));
            } else {
                flush(para, out);
                out.push(Block::Picture(picture));
            }
        }
        Ok(())
    }

    fn table(&mut self, node: Node<'_, '_>, out: &mut Vec<Block>, depth: u8) -> Result<()> {
        let mut rows = Vec::new();
        for tr in node.children().filter(|n| n.has_tag_name_local("tr")) {
            let mut cells = Vec::new();
            for tc in tr.children().filter(|n| n.has_tag_name_local("tc")) {
                let mut inner = Vec::new();
                self.body(tc, &mut inner, depth + 1)?;
                let mut cell = Para::default();
                for block in inner {
                    match block {
                        Block::Para(p) => {
                            if !cell.pieces.is_empty() {
                                cell.pieces.push(Piece::Break);
                            }
                            cell.align = p.align;
                            if let Some(m) = p.marker {
                                cell.pieces
                                    .push(Piece::Text(format!("{m} "), Style::default()));
                            }
                            cell.pieces.extend(p.pieces);
                        }
                        Block::Picture(p) => cell.pieces.push(Piece::Picture(p)),
                        _ => {}
                    }
                }
                let span = child(tc, "tcPr")
                    .and_then(|p| child(p, "gridSpan"))
                    .and_then(|n| attr(n, "val"))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1);
                cells.push(cell);
                cells.extend((1..span.min(64)).map(|_| Para::default()));
            }
            let header = child(tr, "trPr").is_some_and(|p| on(Some(p), "tblHeader"));
            rows.push(Row { cells, header });
        }
        if rows.iter().all(|r| r.cells.len() <= 1) {
            for row in rows {
                out.extend(row.cells.into_iter().map(Block::Para));
            }
        } else {
            out.push(Block::Table(rows));
        }
        Ok(())
    }
}

fn flush(para: &mut Para, out: &mut Vec<Block>) {
    let pieces = std::mem::take(&mut para.pieces);
    let done = Para {
        pieces,
        level: para.level,
        align: para.align,
        indent: para.indent,
        marker: para.marker.take(),
        quote: 0,
    };
    if !done.pieces.is_empty() {
        out.push(Block::Para(done));
    }
}

fn number(n: u32, format: &str) -> String {
    let letters = |base: u8| {
        let mut n = n;
        let mut s = String::new();
        while n > 0 {
            n -= 1;
            s.insert(0, (base + (n % 26) as u8) as char);
            n /= 26;
        }
        s
    };
    let roman = || {
        let mut n = n.min(3999);
        let mut s = String::new();
        for (v, r) in [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ] {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        s
    };
    const HAN: [&str; 10] = ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    match format {
        "lowerLetter" => format!("{}.", letters(b'a')),
        "upperLetter" => format!("{}.", letters(b'A')),
        "lowerRoman" => format!("{}.", roman()),
        "upperRoman" => format!("{}.", roman().to_uppercase()),
        f if f.contains("hinese") || f.contains("ideograph") => {
            let (tens, ones) = (n as usize / 10, n as usize % 10);
            let ones_text = if ones > 0 { HAN[ones] } else { "" };
            match tens {
                0 => format!("{}、", HAN[ones]),
                1 => format!("十{ones_text}、"),
                2..=9 => format!("{}十{ones_text}、", HAN[tens]),
                _ => format!("{n}、"),
            }
        }
        _ => format!("{n}."),
    }
}

/// `page 2` before `page 10`.
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut digits = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_digit() && digits.len() < 18 {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push((digits.parse().unwrap_or(0), std::mem::take(&mut word)));
                digits.clear();
            }
            word.push(c);
        }
    }
    out.push((digits.parse().unwrap_or(0), word));
    out
}

pub(super) fn comic(bytes: &[u8]) -> Result<Vec<(Option<String>, Picture)>> {
    let mut parts = Parts::open(bytes)?;
    let mut names: Vec<String> = parts
        .list()
        .into_iter()
        .filter(|n| {
            !n.starts_with("__MACOSX")
                && !n.rsplit('/').next().unwrap_or(n).starts_with('.')
                && super::is_picture_name(n)
        })
        .collect();
    names.sort_by_cached_key(|n| natural(n));
    let mut out = Vec::new();
    let mut folder = String::new();
    for name in names {
        let Some(bytes) = parts.read(&name)? else {
            return Err(bad(
                ImportErrorKind::ArchiveSizeLimit,
                "unpacked archive exceeds 1 GB limit",
            ));
        };
        // One damaged page should not close the whole comic.
        let Ok(picture) = Picture::load(&bytes) else {
            continue;
        };
        let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
        let label = dir.rsplit('/').next().unwrap_or(dir).to_owned();
        let new = !label.is_empty() && folder != dir;
        folder = dir.to_owned();
        out.push((new.then_some(label), picture));
    }
    if out.is_empty() {
        return Err(YejianError::import(ImportErrorKind::EmptyComic));
    }
    Ok(out)
}

/// Pictures of a FictionBook sit at the end of the file as base64.
pub(super) fn fiction_book_parts(source: &str) -> (HashMap<String, String>, [Option<String>; 2]) {
    let mut out = HashMap::new();
    let Ok(doc) = xml(source) else {
        return (out, [None, None]);
    };
    for n in doc.descendants().filter(|n| n.has_tag_name_local("binary")) {
        if let (Some(id), Some(data)) = (attr(n, "id"), n.text()) {
            out.insert(id.to_owned(), data.split_whitespace().collect());
        }
    }
    let info = doc
        .descendants()
        .find(|n| n.has_tag_name_local("title-info"));
    let title = info
        .and_then(|i| child(i, "book-title"))
        .and_then(|n| n.text())
        .map(str::to_owned);
    let author = info.and_then(|i| child(i, "author")).map(|a| {
        a.children()
            .filter(Node::is_element)
            .filter(|n| n.tag_name().name().ends_with("-name"))
            .filter_map(|n| n.text())
            .collect::<Vec<_>>()
            .join(" ")
    });
    (out, [title, author])
}
