//! Local, repeatable reader microbenchmarks. No network or user documents required.
//! Run with the bundled PDFium library available and --release.
use std::{hint::black_box, path::Path, time::Instant};

use yejian_core::{
    PageTextData, PdfEngine, RenderPageRequest, RenderTileRequest, SearchOptions,
    ThemeRenderOptions, resolve_paper_ink,
    search::{compile_search_regex, search_page_text_with_regex},
};

fn measure<T>(label: &str, repetitions: usize, mut run: impl FnMut() -> T) {
    for _ in 0..4 {
        black_box(run());
    }
    let mut samples = [0.0; 15];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..repetitions {
            black_box(run());
        }
        *sample = start.elapsed().as_secs_f64() * 1e6 / repetitions as f64;
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{label}: median {:.2} µs (p25 {:.2}, p75 {:.2})",
        samples[7], samples[3], samples[11]
    );
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let engine = PdfEngine::pdfium_only().expect("set YEJIAN_PDFIUM_LIB_DIR");
    let doc = engine
        .open_file(&root.join("mcp/assets/sample-yejian.pdf"), None)
        .unwrap();
    let theme = ThemeRenderOptions::new(resolve_paper_ink(Some("original"), None, None).unwrap());
    let page = RenderPageRequest::at_width(1, 2048);
    let tile = RenderTileRequest::new(1, 6.0, 0, 0, 1024, 1024);
    let native = doc.render_page(&page).unwrap();
    let actual = doc.render_page_themed(&page, &theme).unwrap();
    assert_eq!(native.image, actual.image);
    assert_eq!(
        doc.render_tile(&tile).unwrap().image,
        doc.render_tile_themed(&tile, &theme).unwrap().image
    );
    println!(
        "{}×{} • {} RGBA bytes",
        native.width,
        native.height,
        native.image.as_raw().len()
    );
    measure("PDFium original page", 4, || {
        doc.render_page_themed(&page, &theme).unwrap()
    });
    measure("PDFium original tile", 8, || {
        doc.render_tile_themed(&tile, &theme).unwrap()
    });
    let mut opts = SearchOptions::literal("needle");
    opts.case_sensitive = true;
    let re = compile_search_regex(&opts).unwrap();
    for (name, count) in [("short page", 250), ("dense page", 20_000)] {
        let text = format!("{} needle | needle | needle", "中文abc".repeat(count));
        let data = PageTextData {
            page: 1,
            text,
            chars: vec![],
            words: vec![],
        };
        measure(name, 100, || {
            search_page_text_with_regex(black_box(&data), &re, false, 100).unwrap()
        });
    }
}
