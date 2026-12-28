use std::io::{Cursor, Write as _};

use super::*;
use crate::{PdfEngine, RenderPageRequest, SearchOptions, YejianDocument, search_document};
use zip::{ZipWriter, write::SimpleFileOptions};

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A picture whose left half is red and right half is blue.
fn picture(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, _| {
        image::Rgb(if x < w / 2 {
            [220, 20, 20]
        } else {
            [20, 40, 220]
        })
    });
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// Both engines must read what the importer writes.
fn open(name: &str, bytes: &[u8]) -> Vec<YejianDocument> {
    let mut engines = vec![PdfEngine::hayro_only()];
    engines.extend(PdfEngine::pdfium_only());
    engines
        .iter()
        .map(|e| {
            let doc = e
                .open_bytes(bytes.to_vec(), name, None)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!(doc.file_size_bytes(), bytes.len() as u64);
            doc
        })
        .collect()
}

fn text(doc: &YejianDocument) -> String {
    (1..=doc.page_count())
        .map(|p| doc.extract_plain_text(p).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect()
}

fn epub(extra: &[(&str, &[u8])]) -> Vec<u8> {
    let cover = picture(600, 900, image::ImageFormat::Jpeg);
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#),
        ("OEBPS/book.opf", r#"<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>呐喊</dc:title><dc:creator>鲁迅</dc:creator></metadata><manifest>
            <item id="c" href="cover.xhtml" media-type="application/xhtml+xml"/><item id="a" href="text/ch%201.xhtml" media-type="application/xhtml+xml"/>
            <item id="b" href="text/ch2.xhtml" media-type="application/xhtml+xml"/><item id="s" href="s.css" media-type="text/css"/>
            <item id="n" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="c"/><itemref idref="a"/><itemref idref="b"/></spine></package>"#.as_bytes()),
        ("OEBPS/s.css", b".hide{display:none} p.mid{text-align:center}"),
        ("OEBPS/nav.xhtml", r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><nav epub:type="toc"><ol><li><a href="text/ch%201.xhtml">狂人日记</a><ol><li><a href="text/ch%201.xhtml#two">第二节</a></li></ol></li><li><a href="text/ch2.xhtml">孔乙己</a></li></ol></nav></html>"#.as_bytes()),
        ("OEBPS/cover.xhtml", br#"<html><head><title/></head><body><svg xmlns:xlink="x"><image xlink:href="img/Cover.JPG"/></svg></body></html>"#),
        ("OEBPS/img/cover.jpg", &cover),
        ("OEBPS/text/ch 1.xhtml", r#"<?xml version="1.0"?><html><head><title>x</title></head><body><h1>狂人日记</h1><p>今天晚上，很好的<em>月光</em>。&nbsp;I saw the moon.</p><p class="hide">SECRET</p>
            <h2 id="two">二</h2><p>详见<a href="ch2.xhtml#end">下一篇</a>与<a href="https://example.com/a">网页</a>，<a href="javascript:alert(1)">别点</a>。</p></body></html>"#.as_bytes()),
        ("OEBPS/text/ch2.xhtml", r#"<html><body><h1>孔乙己</h1><p id="end">鲁镇的酒店的格局。</p></body></html>"#.as_bytes()),
    ];
    files.extend_from_slice(extra);
    archive(&files)
}

#[test]
fn epub_keeps_text_contents_links_and_cover() {
    for doc in open("book.epub", &epub(&[])) {
        assert_eq!(doc.source_format(), SourceFormat::Epub);
        assert_eq!(doc.page_count(), 3, "a cover and two chapters");
        let all = squeeze(&text(&doc));
        assert!(all.contains("今天晚上，很好的月光。"), "{all}");
        assert!(all.contains("Isawthemoon."), "{all}");
        assert!(!all.contains("SECRET"));
        let meta = doc.metadata().unwrap();
        assert_eq!(meta.title.as_deref(), Some("呐喊"));
        assert_eq!(meta.author.as_deref(), Some("鲁迅"));
        // The cover fills the page: its corners are picture, not paper.
        let page = doc
            .render_page(&RenderPageRequest::at_width(1, 499))
            .unwrap();
        let red = page.image.get_pixel(60, 350);
        assert!(red[0] > 180 && red[2] < 90, "{red:?}");
        if doc.backend_kind() == crate::BackendKind::Pdfium {
            let toc = crate::flatten_outline(&doc.outline().unwrap(), 20);
            let got: Vec<_> = toc
                .iter()
                .map(|t| (t.title.as_str(), t.page, t.level))
                .collect();
            let base = got[0].2;
            assert_eq!(
                got,
                [
                    ("狂人日记", Some(2), base),
                    ("第二节", Some(2), base + 1),
                    ("孔乙己", Some(3), base)
                ]
            );
            let links = doc.page_links(2).unwrap();
            assert_eq!(links.len(), 2, "script links are dropped: {links:?}");
        }
    }
}

#[test]
fn protected_and_damaged_books_are_refused_with_a_reason() {
    let engine = PdfEngine::hayro_only();
    let locked = epub(&[(
        "META-INF/encryption.xml",
        br#"<encryption><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></encryption>"#,
    )]);
    assert!(matches!(
        engine.open_bytes(locked, "a.epub", None),
        Err(YejianError::ProtectedBook)
    ));
    let fonts = epub(&[(
        "META-INF/encryption.xml",
        br#"<encryption><EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/></encryption>"#,
    )]);
    assert!(engine.open_bytes(fonts, "a.epub", None).is_ok());
    let book = epub(&[]);
    for (name, bytes) in [
        ("cut.epub", book[..book.len() / 2].to_vec()),
        ("empty.txt", b"  \n ".to_vec()),
        ("binary.md", vec![0; 64]),
        ("bad.png", b"\x89PNG\r\n\x1a\nnope".to_vec()),
        ("bad.svg", b"<svg".to_vec()),
        ("none.cbz", archive(&[("a.txt", b"x")])),
        ("not.pdf", b"hello".to_vec()),
        ("what.xyz", b"hello".to_vec()),
        ("old.doc", b"\xd0\xcf\x11\xe0".to_vec()),
    ] {
        assert!(engine.open_bytes(bytes, name, None).is_err(), "{name}");
    }
}

#[test]
fn docx_reads_styles_lists_tables_notes_and_pictures() {
    let png = picture(200, 100, image::ImageFormat::Png);
    let w = r#"xmlns:w="w" xmlns:r="r" xmlns:a="a" xmlns:wp="wp" xmlns:mc="mc""#;
    let document = format!(
        r#"<w:document {w}><w:body>
        <w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>实验报告</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">水的化学式是 H</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="subscript"/></w:rPr><w:t>2</w:t></w:r><w:r><w:t>O</w:t></w:r><w:r><w:footnoteReference w:id="7"/></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Second</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>HIDDEN</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>甲</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>乙</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing><wp:extent cx="1905000" cy="952500"/><a:blip r:embed="p1"/></w:drawing></mc:Choice><mc:Fallback><w:t>TWICE</w:t></mc:Fallback></mc:AlternateContent></w:r></w:p>
        </w:body></w:document>"#
    );
    let bytes = archive(&[
        ("word/document.xml", document.as_bytes()),
        ("word/_rels/document.xml.rels", br#"<Relationships><Relationship Id="p1" Target="media/a.png"/></Relationships>"#),
        ("word/styles.xml", br#"<w:styles xmlns:w="w"><w:style w:styleId="1"><w:name w:val="heading 1"/></w:style></w:styles>"#),
        ("word/numbering.xml", br#"<w:numbering xmlns:w="w"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="3"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#),
        ("word/footnotes.xml", r#"<w:footnotes xmlns:w="w"><w:footnote w:id="7"><w:p><w:r><w:t>见教材</w:t></w:r></w:p></w:footnote></w:footnotes>"#.as_bytes()),
        ("word/media/a.png", &png),
    ]);
    for doc in open("report.docx", &bytes) {
        let all = squeeze(&text(&doc));
        for part in [
            "实验报告",
            "H2O",
            "1.",
            "2.",
            "Second",
            "甲",
            "乙",
            "[1]",
            "见教材",
        ] {
            assert!(all.contains(part), "{part} in {all}");
        }
        assert!(!all.contains("HIDDEN") && !all.contains("TWICE"), "{all}");
        let boxes = doc
            .image_object_boxes(1, 499, 709, crate::PageRotation::Deg0)
            .unwrap();
        if doc.backend_kind() == crate::BackendKind::Pdfium {
            assert_eq!(boxes.len(), 1);
        }
    }
}

#[test]
fn markdown_sets_every_block_and_reads_only_pictures_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let inner = dir.path().join("notes");
    std::fs::create_dir(&inner).unwrap();
    let png = picture(300, 200, image::ImageFormat::Png);
    std::fs::write(inner.join("图 1.png"), &png).unwrap();
    std::fs::write(dir.path().join("outside.png"), &png).unwrap();
    let source = "---\ntitle: x\n---\n# Title 标题\n\nSee [below](#表-table) and **bold *both***.\n\n- one\n  - two\n- [x] done\n\n> quoted\n\n```rust\nfn main() {}\n```\n\n## 表 Table\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![in](图%201.png)\n\n![OUTSIDE](../outside.png) ![REMOTE](https://example.com/a.png)\n\n<b>raw</b>\n";
    let path = inner.join("a.md");
    std::fs::write(&path, source).unwrap();
    let doc = PdfEngine::auto().open_file(&path, None).unwrap();
    let all = squeeze(&text(&doc));
    for part in [
        "Title标题",
        "boldboth",
        "fnmain(){}",
        "quoted",
        "[OUTSIDE]",
        "[REMOTE]",
        "raw",
    ] {
        assert!(all.contains(part), "{part} in {all}");
    }
    assert!(!all.contains("title:x"), "front matter is hidden: {all}");
    assert_eq!(doc.metadata().unwrap().title.as_deref(), Some("Title 标题"));
    if doc.backend_kind() == crate::BackendKind::Pdfium {
        let boxes = doc
            .image_object_boxes(1, 499, 709, crate::PageRotation::Deg0)
            .unwrap();
        assert_eq!(boxes.len(), 1, "one local picture");
        assert_eq!(doc.page_links(1).unwrap().len(), 1);
    }
    // Bytes alone have no folder to read from.
    let doc = PdfEngine::hayro_only()
        .open_bytes(source.as_bytes().to_vec(), "a.md", None)
        .unwrap();
    assert!(squeeze(&text(&doc)).contains("[in]"));
}

#[test]
fn novels_find_chapters_in_any_common_encoding() {
    let mut novel = String::from("第一卷 起\n第一章 初见\n");
    for _ in 0..60 {
        novel.push_str("　　他在雨里站了很久，终于开口说道：“我们走吧。”\n");
    }
    novel.push_str("第二章 重逢\n　　第二章的内容还没有写完。\n");
    let (gbk, ..) = encoding_rs::GB18030.encode(&novel);
    let mut wide = vec![0xff, 0xfe];
    wide.extend(novel.encode_utf16().flat_map(u16::to_le_bytes));
    for bytes in [novel.as_bytes(), &gbk[..], &wide[..]] {
        for doc in open("novel.txt", bytes) {
            assert!(squeeze(&text(&doc)).contains("他在雨里站了很久"));
            let hits = search_document(&doc, &SearchOptions::literal("重逢")).unwrap();
            assert!(hits.total_matches >= 1);
            if doc.backend_kind() == crate::BackendKind::Pdfium {
                let toc = crate::flatten_outline(&doc.outline().unwrap(), 9);
                let titles: Vec<_> = toc.iter().map(|t| t.title.as_str()).collect();
                assert_eq!(titles, ["第一卷 起", "第一章 初见", "第二章 重逢"]);
                assert_eq!(toc[2].page, Some(doc.page_count()));
            }
        }
    }
}

#[test]
fn dashes_and_ellipses_follow_the_language_around_them() {
    use super::fonts::{FontBook, KAI_FACE};
    let mut fonts = FontBook::shared().lock().unwrap();
    for c in ['—', '…', '”'] {
        assert_eq!(fonts.pick(c, false, false, false, true), KAI_FACE);
        assert_ne!(fonts.pick(c, false, false, false, false), KAI_FACE);
    }
    drop(fonts);
    let line = "“因为我倒要……”——他说";
    for doc in open("a.md", format!("{line}。Wait… “yes” — he said.").as_bytes()) {
        let text = squeeze(&text(&doc));
        assert!(text.contains(line), "{text}");
        assert!(text.contains("Wait…“yes”—hesaid."), "{text}");
    }
}

#[test]
fn pictures_keep_every_pixel_and_their_orientation() {
    use image::ImageFormat as F;
    for (ext, format) in [
        ("png", F::Png),
        ("jpg", F::Jpeg),
        ("webp", F::WebP),
        ("gif", F::Gif),
        ("bmp", F::Bmp),
        ("tiff", F::Tiff),
    ] {
        for doc in open(&format!("a.{ext}"), &picture(1200, 600, format)) {
            assert_eq!(doc.source_format(), SourceFormat::Image);
            let size = doc.page_size_pt(1).unwrap();
            assert!((size.width / size.height - 2.0).abs() < 0.01);
            // At the source resolution the edge between the halves is one pixel wide.
            let page = doc
                .render_page(&RenderPageRequest::at_width(1, 1200))
                .unwrap();
            let (l, r) = (
                page.image.get_pixel(590, 300),
                page.image.get_pixel(610, 300),
            );
            assert!(l[0] > 200 && l[2] < 60, "{ext} {l:?}");
            assert!(r[2] > 200 && r[0] < 60, "{ext} {r:?}");
        }
    }
    // EXIF 6: the camera was turned, so the stored left edge is the upright top edge.
    let mut jpg = picture(400, 200, F::Jpeg);
    let exif: &[u8] = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    jpg.splice(2..2, exif.iter().copied());
    for doc in open("turned.jpg", &jpg) {
        let size = doc.page_size_pt(1).unwrap();
        assert!(size.height > size.width);
        let page = doc
            .render_page(&RenderPageRequest::at_width(1, 200))
            .unwrap();
        let (top, low) = (
            page.image.get_pixel(100, 40),
            page.image.get_pixel(100, 360),
        );
        assert!(top[0] > 180 && low[2] > 180, "{top:?} {low:?}");
    }
}

#[test]
fn comics_sort_naturally_and_skip_damaged_pages() {
    let page = picture(300, 450, image::ImageFormat::Jpeg);
    let wide = picture(900, 450, image::ImageFormat::Png);
    let bytes = archive(&[
        ("ch1/10.png", &wide),
        ("ch1/2.jpg", &page),
        ("ch1/1.jpg", &page),
        ("ch1/3.jpg", b"broken"),
        ("__MACOSX/ch1/1.jpg", &page),
        ("ch2/1.jpg", &page),
    ]);
    for doc in open("a.cbz", &bytes) {
        assert_eq!(doc.page_count(), 4);
        let wide: Vec<bool> = (1..=4)
            .map(|p| {
                let s = doc.page_size_pt(p).unwrap();
                assert!((s.height - 842.0).abs() < 1.0);
                s.width > s.height
            })
            .collect();
        assert_eq!(wide, [false, false, true, false]);
    }
}

#[test]
fn svg_stays_vector_and_cannot_read_files() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("s.png");
    std::fs::write(&secret, picture(40, 40, image::ImageFormat::Png)).unwrap();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><rect width="50" height="100" fill="#c00"/><text x="55" y="60" font-size="20">页A</text><image x="60" y="0" width="40" height="40" xlink:href="{}"/></svg>"##,
        secret.display()
    );
    for doc in open("a.svg", svg.as_bytes()) {
        assert!(squeeze(&text(&doc)).contains("页A"));
        let page = doc
            .render_page(&RenderPageRequest::at_width(1, 4000))
            .unwrap();
        // Forty times larger, the edge is still sharp.
        assert_eq!(page.image.get_pixel(1990, 2000).0[..3], [204, 0, 0]);
        assert_eq!(page.image.get_pixel(2010, 2000).0[..3], [255, 255, 255]);
        assert_eq!(page.image.get_pixel(3200, 800).0[..3], [255, 255, 255]);
    }
}

#[test]
fn tables_code_and_fiction_book_open() {
    for doc in open(
        "a.csv",
        "名称,\"值, 单位\"\n水,\"18 \"\"g\"\"\"\n".as_bytes(),
    ) {
        let all = squeeze(&text(&doc));
        assert!(all.contains("值,单位") && all.contains("18\"g\""), "{all}");
    }
    for doc in open("a.rs", b"fn main() {\n\tprintln!(\"hi\");\n}\n") {
        assert!(squeeze(&text(&doc)).contains("println!(\"hi\");"));
    }
    let fb2 = r#"<?xml version="1.0"?><FictionBook xmlns:l="x"><description><title-info><book-title>T</book-title><author><first-name>A</first-name><last-name>B</last-name></author></title-info></description><body><section><title><p>One</p></title><p>Text <emphasis>here</emphasis>.</p></section></body></FictionBook>"#;
    for doc in open("a.fb2", fb2.as_bytes()) {
        let all = squeeze(&text(&doc));
        assert!(all.contains("One") && all.contains("Texthere."), "{all}");
        assert_eq!(doc.metadata().unwrap().author.as_deref(), Some("A B"));
    }
}

#[test]
fn formats_are_told_apart_by_content() {
    let png = picture(4, 4, image::ImageFormat::Png);
    assert_eq!(
        SourceFormat::detect("a.jpg", &png),
        Some(SourceFormat::Image)
    );
    assert_eq!(
        SourceFormat::detect("noext", b"%PDF-1.7"),
        Some(SourceFormat::Pdf)
    );
    assert_eq!(
        SourceFormat::detect("a.epub", b"%PDF-1.7"),
        Some(SourceFormat::Pdf)
    );
    assert_eq!(
        SourceFormat::detect("a.rs", b"const M: &[u8] = b\"%PDF-\";"),
        Some(SourceFormat::Code)
    );
    assert_eq!(SourceFormat::detect("a.bin", b"hello"), None);
    for (.., extensions) in OPEN_GROUPS {
        for ext in *extensions {
            assert!(is_supported_path(Path::new(&format!("A.{ext}"))), "{ext}");
        }
    }
    assert!(!is_supported_path(Path::new("a.exe")));
}

#[test]
fn toolbox_merges_books_and_pictures_into_one_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let book = dir.path().join("a.epub");
    let photo = dir.path().join("b.png");
    std::fs::write(&book, epub(&[])).unwrap();
    std::fs::write(&photo, picture(80, 40, image::ImageFormat::Png)).unwrap();
    let out = dir.path().join("all.pdf");
    let made = crate::merge_pdfs(&[book.as_path(), photo.as_path()], &out, false).unwrap();
    assert_eq!(made.page_count, 4);
    let doc = PdfEngine::hayro_only().open_file(&out, None).unwrap();
    assert_eq!(
        (doc.page_count(), doc.source_format()),
        (4, SourceFormat::Pdf)
    );
}

#[test]
fn missing_characters_are_counted_in_every_document() {
    // Not assigned, so no font has it.
    let source = "text \u{50005}";
    let count = || {
        to_pdf(source.as_bytes(), "a.txt", SourceFormat::Text, None)
            .unwrap()
            .missing_glyphs
    };
    let first = count();
    assert_eq!(
        count(),
        first,
        "an earlier document must not hide the warning"
    );
}

#[test]
fn hidden_html_leaves_no_pictures_items_or_table_cells() {
    use base64::Engine as _;
    let png = picture(300, 200, image::ImageFormat::Png);
    let png = base64::engine::general_purpose::STANDARD.encode(png);
    let shown = format!(r#"<img src="data:image/png;base64,{png}">"#);
    let page = |extra: &str| {
        format!(
            "<style>.x{{display:none}}</style><p>before</p>{extra}<table><tr><td>a</td><td>b\
             <table hidden><tr><td>no</td><td>NO</td></tr></table></td></tr>\
             <tr class=x><td>gone</td><td>gone</td></tr><tr><td>c</td><td>d</td></tr></table>\
             <ol><li>one</li><li class=x>gone</li><li>two</li></ol>"
        )
    };
    let hidden = [
        shown.replace("<img", "<img style=\"display:none\""),
        shown.replace("<img", "<img class=x"),
        shown.replace("<img", "<img hidden"),
    ]
    .concat();
    for doc in open("a.html", page(&hidden).as_bytes()) {
        let all = squeeze(&text(&doc));
        assert!(all.contains("before") && all.contains("2.two"), "{all}");
        assert!(
            !all.to_lowercase().contains("gone") && !all.contains("NO"),
            "{all}"
        );
        if doc.backend_kind() == crate::BackendKind::Pdfium {
            let boxes = |d: &YejianDocument| {
                d.image_object_boxes(1, 499, 709, crate::PageRotation::Deg0)
                    .unwrap()
                    .len()
            };
            assert_eq!(boxes(&doc), 0);
            let with = open("b.html", page(&shown).as_bytes());
            assert_eq!(boxes(with.last().unwrap()), 1);
        }
    }
}

#[test]
fn csv_separators_inside_quotes_do_not_count() {
    let book = markup::csv(
        "\"alpha;beta;\"\"x\"\";gamma\",value\n\"one;two;three\",42\n",
        false,
    );
    let typeset::Block::Table(rows) = &book.blocks[0] else {
        panic!("a table")
    };
    assert_eq!(
        rows.iter().map(|r| r.cells.len()).collect::<Vec<_>>(),
        [2, 2]
    );
    let semicolons = markup::csv("a;b;c\n1,5;2;3\n", false);
    let typeset::Block::Table(rows) = &semicolons.blocks[0] else {
        panic!("a table")
    };
    assert_eq!(rows[1].cells.len(), 3);
}

#[test]
fn explicit_heading_ids_are_link_targets() {
    let source = "[jump](#intro) and [slug](#introduction)\n\n## Introduction {#intro}\n\nText\n";
    for doc in open("a.md", source.as_bytes()) {
        if doc.backend_kind() == crate::BackendKind::Pdfium {
            assert_eq!(doc.page_links(1).unwrap().len(), 2);
        }
    }
}

#[test]
fn svg_opens_behind_a_long_comment() {
    let svg = format!(
        "<?xml version=\"1.0\"?><!--{}--><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"90\" height=\"60\"><path d=\"M0 0h90v60z\"/></svg>",
        "x".repeat(6000)
    );
    for doc in open("a.svg", svg.as_bytes()) {
        assert_eq!(doc.page_count(), 1);
    }
    assert!(
        picture::Picture::load(svg.as_bytes()).is_ok(),
        "inside a book"
    );
}

#[test]
fn import_error_kinds_have_unique_codes_and_readable_display() {
    use std::collections::HashSet;

    let mut codes = HashSet::new();
    let mut summaries = HashSet::new();
    for kind in ImportErrorKind::ALL {
        assert!(!kind.code().is_empty());
        assert!(!kind.summary_en().is_empty());
        assert!(codes.insert(kind.code()), "duplicate code: {}", kind.code());
        assert!(
            summaries.insert(kind.summary_en()),
            "duplicate summary: {}",
            kind.summary_en()
        );

        let bare = YejianError::import(kind);
        assert_eq!(bare.to_string(), kind.summary_en());

        let detailed = YejianError::import_with_detail(kind, "extra context");
        assert_eq!(
            detailed.to_string(),
            format!("{}: extra context", kind.summary_en())
        );
    }
}

#[test]
fn structured_import_error_kinds_match_failure_causes() {
    let engine = PdfEngine::hayro_only();
    let book = epub(&[]);

    let cases: Vec<(&str, Vec<u8>, ImportErrorKind)> = vec![
        ("what.xyz", b"hello".to_vec(), ImportErrorKind::UnsupportedFormat),
        ("old.doc", b"\xd0\xcf\x11\xe0".to_vec(), ImportErrorKind::UnsupportedFormat),
        ("empty.txt", b"  \n ".to_vec(), ImportErrorKind::EmptyFile),
        ("binary.md", vec![0; 64], ImportErrorKind::BinaryTextFile),
        (
            "cut.epub",
            book[..book.len() / 2].to_vec(),
            ImportErrorKind::InvalidArchive,
        ),
        (
            "missing-rootfile.epub",
            archive(&[("META-INF/container.xml", b"<container/>")]),
            ImportErrorKind::MissingArchiveStructure,
        ),
        (
            "bad-xml.epub",
            archive(&[("META-INF/container.xml", b"<container><broken")]),
            ImportErrorKind::MalformedXml,
        ),
        (
            "empty.epub",
            archive(&[
                (
                    "META-INF/container.xml",
                    br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
                ),
                ("book.opf", br#"<package><manifest/><spine/></package>"#),
            ]),
            ImportErrorKind::EmptyBook,
        ),
        (
            "missing-body.docx",
            archive(&[("word/document.xml", b"<w:document xmlns:w=\"w\"/>")]),
            ImportErrorKind::MissingArchiveStructure,
        ),
        (
            "none.cbz",
            archive(&[("a.txt", b"x")]),
            ImportErrorKind::EmptyComic,
        ),
        (
            "bad.png",
            b"\x89PNG\r\n\x1a\nnope".to_vec(),
            ImportErrorKind::InvalidImage,
        ),
        (
            "bad.svg",
            b"<svg".to_vec(),
            ImportErrorKind::InvalidImage,
        ),
    ];

    for (name, bytes, expected) in cases {
        let err = engine
            .open_bytes(bytes, name, None)
            .expect_err(&format!("{name} should fail"));
        match err {
            YejianError::Import { kind, .. } => {
                assert_eq!(kind, expected, "unexpected ImportErrorKind for {name}");
            }
            other => panic!("expected YejianError::Import for {name}, got {other:?}"),
        }
    }
}

#[test]
fn skipped_local_images_counts_unresolved_local_refs_only() {
    use base64::Engine as _;

    let engine = PdfEngine::hayro_only();
    let png = picture(16, 16, image::ImageFormat::Png);
    let data_url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    );

    // Markdown with 2 local image paths + 1 remote URL + 1 valid data URI -> 2 skipped.
    let md = format!(
        "# Report\n\n![one](images/one.png)\n\n![two](./two.jpg)\n\n![remote](https://example.com/pic.png)\n\n![embedded]({data_url})\n"
    );
    let doc = engine
        .open_bytes(md.into_bytes(), "report.md", None)
        .expect("open markdown");
    assert_eq!(doc.skipped_local_images(), 2);

    // HTML with 2 local image paths + 1 protocol-relative URL + 1 data URI -> 2 skipped.
    let html = format!(
        "<html><body><img src=\"a.png\" alt=\"a\"><img src=\"sub/b.webp\" alt=\"b\"><img src=\"//cdn.example.com/c.png\"><img src=\"{data_url}\"></body></html>"
    );
    let doc = engine
        .open_bytes(html.into_bytes(), "page.html", None)
        .expect("open html");
    assert_eq!(doc.skipped_local_images(), 2);

    // Markdown and HTML with only data: URIs and remote URLs -> 0 skipped.
    let md_embedded = format!("# Only Embedded\n\n![ok]({data_url})\n\n![remote](http://example.com/x.png)\n");
    let doc = engine
        .open_bytes(md_embedded.into_bytes(), "embedded.md", None)
        .expect("open embedded markdown");
    assert_eq!(doc.skipped_local_images(), 0);

    let html_embedded = format!(
        "<html><body><img src=\"{data_url}\" alt=\"ok\"><img src=\"https://example.com/y.png\"></body></html>"
    );
    let doc = engine
        .open_bytes(html_embedded.into_bytes(), "embedded.html", None)
        .expect("open embedded html");
    assert_eq!(doc.skipped_local_images(), 0);
}

#[test]
fn parts_charges_budget_on_oversized_reads_and_fails_fast() {
    let big = vec![b'A'; 150];
    let small = vec![b'B'; 40];
    let bytes = archive(&[("big.txt", &big), ("small.txt", &small)]);
    let mut parts = archive::Parts::open_with_limits(&bytes, 100, 250).unwrap();

    // Missing optional resource is skipped without charging budget.
    assert_eq!(parts.read("missing.txt").unwrap(), None);
    assert_eq!(parts.left(), 250);

    // Repeated reads of a valid small entry succeed within budget.
    assert_eq!(parts.read("small.txt").unwrap().as_deref(), Some(&small[..]));
    assert_eq!(parts.left(), 210);
    assert_eq!(parts.read("small.txt").unwrap().as_deref(), Some(&small[..]));
    assert_eq!(parts.left(), 170);

    // Oversized read charges limit + 1 (101) bytes before returning Ok(None).
    assert_eq!(parts.read("big.txt").unwrap(), None);
    assert_eq!(parts.left(), 69);

    // Repeated reference to the rejected entry charges without re-decompressing and fails once exhausted.
    let err = parts.read("big.txt").unwrap_err();
    assert!(
        matches!(err, YejianError::Import { kind: crate::ImportErrorKind::ArchiveSizeLimit, .. }),
        "unexpected error: {err:?}"
    );
    assert_eq!(parts.left(), 0);

    // Once exhausted, subsequent reads fail fast without opening another entry.
    let err = parts.read("small.txt").unwrap_err();
    assert!(
        matches!(err, YejianError::Import { kind: crate::ImportErrorKind::ArchiveSizeLimit, .. }),
        "unexpected error: {err:?}"
    );
}

fn archive_with_large_entry(
    files: &[(&str, &[u8])],
    large_name: &str,
    large_bytes: usize,
) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.start_file(large_name, SimpleFileOptions::default())
        .unwrap();
    let chunk = [b'A'; 64 * 1024];
    let mut remaining = large_bytes;
    while remaining > 0 {
        let n = remaining.min(chunk.len());
        zip.write_all(&chunk[..n]).unwrap();
        remaining -= n;
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn epub_and_docx_reject_repeated_oversized_entries() {
    // Exercise the same budget ratios without inflating hundreds of MiB in CI.
    let oversized = 16 * 1024 + 1;
    let parts = |bytes| archive::Parts::open_with_limits(bytes, 16 * 1024, 100 * 1024).unwrap();

    // Synthetic EPUB with one oversized compressed entry referenced 8 times before ok.xhtml.
    let itemrefs = "<itemref idref=\"b\"/>".repeat(8);
    let opf = format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest>
            <item id="b" href="bomb.xhtml" media-type="application/xhtml+xml"/>
            <item id="ok" href="ok.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine>{itemrefs}<itemref idref="ok"/></spine></package>"#
    );
    let epub_bytes = archive_with_large_entry(
        &[
            ("mimetype", b"application/epub+zip"),
            (
                "META-INF/container.xml",
                br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#,
            ),
            ("OEBPS/book.opf", opf.as_bytes()),
            ("OEBPS/ok.xhtml", b"<html><body><p>OK</p></body></html>"),
        ],
        "OEBPS/bomb.xhtml",
        oversized,
    );
    let err = archive::epub_parts(parts(&epub_bytes)).err().expect("epub should fail");
    assert!(
        matches!(err, YejianError::Import { kind: crate::ImportErrorKind::ArchiveSizeLimit, .. }),
        "unexpected epub error: {err:?}"
    );

    // Synthetic DOCX referencing one oversized compressed drawing 8 times.
    let drawings = r#"<w:p><w:r><w:drawing><a:blip r:embed="p1"/></w:drawing></w:r></w:p>"#.repeat(8);
    let document = format!(
        r#"<w:document xmlns:w="w" xmlns:r="r" xmlns:a="a"><w:body>{drawings}<w:p><w:r><w:t>OK</w:t></w:r></w:p></w:body></w:document>"#
    );
    let docx_bytes = archive_with_large_entry(
        &[
            ("word/document.xml", document.as_bytes()),
            (
                "word/_rels/document.xml.rels",
                br#"<Relationships><Relationship Id="p1" Target="media/bomb.png"/></Relationships>"#,
            ),
        ],
        "word/media/bomb.png",
        oversized,
    );
    let err = archive::docx_parts(parts(&docx_bytes)).err().expect("docx should fail");
    assert!(
        matches!(err, YejianError::Import { kind: crate::ImportErrorKind::ArchiveSizeLimit, .. }),
        "unexpected docx error: {err:?}"
    );
}

#[test]
fn epub_skips_missing_image_and_allows_repeated_small_image() {
    let small_png = picture(64, 64, image::ImageFormat::Png);
    let ch = br#"<html><body><p>Hello</p><img src="img/missing.png"/><img src="img/small.png"/><img src="img/small.png"/></body></html>"#;
    let bytes = archive(&[
        ("mimetype", b"application/epub+zip"),
        (
            "META-INF/container.xml",
            br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#,
        ),
        (
            "OEBPS/book.opf",
            br#"<package xmlns="http://www.idpf.org/2007/opf"><metadata/><manifest><item id="c" href="ch.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#,
        ),
        ("OEBPS/ch.xhtml", ch),
        ("OEBPS/img/small.png", &small_png),
    ]);
    let doc = PdfEngine::hayro_only()
        .open_bytes(bytes, "images.epub", None)
        .unwrap();
    assert!(squeeze(&text(&doc)).contains("Hello"));
}


#[test]
fn named_books_missing_mandatory_parts_report_the_structure_error() {
    let zip = archive(&[("notes.txt", b"hello")]);
    for name in ["notes.docx", "notes.epub"] {
        let err = PdfEngine::hayro_only().open_bytes(zip.clone(), name, None).unwrap_err();
        assert!(matches!(err, YejianError::Import {
            kind: crate::ImportErrorKind::MissingArchiveStructure, ..
        }), "{name}: {err}");
    }
}
