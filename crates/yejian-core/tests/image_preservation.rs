//! A cropped photo and a transparent cutout can both have a source rectangle
//! extending underneath adjacent text. Only the visible pixels are a photo.

use lopdf::{Document, Object, Stream, dictionary};
use yejian_core::{
    PageRotation, PdfEngine, PixelRect, RenderPageRequest, RenderTileRequest, ThemeRenderOptions,
    YejianDocument, apply_theme_to_image, resolve_paper_ink,
};

fn photo_and_labels() -> YejianDocument {
    let mut pdf = Document::with_version("1.5");
    let pages = pdf.new_object_id();
    let font = pdf.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let gray = pdf.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 8,
            "Height" => 8, "BitsPerComponent" => 8, "ColorSpace" => "DeviceGray",
        },
        [255, 255, 0, 0, 0, 0, 0, 0].repeat(8),
    ));
    let mut image = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => 8,
        "Height" => 8, "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB",
    };
    let pixels = [224, 79, 18].repeat(64);
    let photo = pdf.add_object(Stream::new(image.clone(), pixels.clone()));
    image.set("SMask", gray);
    let cutout = pdf.add_object(Stream::new(image, pixels));
    // An AcroForm widget between the two rows, drawn independently of the
    // page content. It must not vanish as the reader switches to tiles.
    let appearance = pdf.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 100.into(), 16.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        },
        b"BT /F1 12 Tf 2 3 Td (Quantity 8) Tj ET".to_vec(),
    ));
    let widget = pdf.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "F" => 4,
        "Rect" => vec![87.into(), 77.into(), 187.into(), 93.into()],
        "T" => Object::string_literal("order"), "V" => Object::string_literal("Quantity 8"),
        "AP" => dictionary! { "N" => appearance },
    });
    let content = pdf.add_object(Stream::new(
        dictionary! {},
        b"q 20 95 50 60 re W* n 200 0 0 60 20 95 cm /Photo Do Q
          q 200 0 0 60 20 15 cm /Cutout Do Q
          BT /F1 16 Tf 87 119 Td (Milk Tea 123) Tj 0 -80 Td (Milk Tea 123) Tj ET"
            .to_vec(),
    ));
    let page = pdf.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Contents" => content,
        "Resources" => dictionary! {
            "Font" => dictionary! { "F1" => font },
            "XObject" => dictionary! { "Photo" => photo, "Cutout" => cutout },
        },
        "MediaBox" => vec![0.into(), 0.into(), 240.into(), 170.into()],
        "Annots" => vec![widget.into()],
    });
    pdf.objects.insert(
        pages,
        dictionary! {
            "Type" => "Pages", "Count" => 1, "Kids" => vec![page.into()],
        }
        .into(),
    );
    let root = pdf.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages,
        "AcroForm" => dictionary! { "Fields" => vec![widget.into()] },
    });
    pdf.trailer.set("Root", root);
    let mut bytes = Vec::new();
    pdf.save_to(&mut bytes).unwrap();
    PdfEngine::pdfium_only()
        .unwrap()
        .open_bytes(bytes, "photo-and-labels.pdf", None)
        .unwrap()
}

fn theme(id: &str) -> ThemeRenderOptions {
    ThemeRenderOptions::new(resolve_paper_ink(Some(id), None, None).unwrap())
}

#[test]
fn image_metadata_intersects_the_clip_before_rotation() {
    let doc = photo_and_labels();
    let boxes = doc
        .image_object_boxes(1, 480, 340, PageRotation::Deg0)
        .unwrap();
    assert_eq!(boxes[0], PixelRect::new(40, 30, 140, 150));
    let rotated = doc
        .image_object_boxes(1, 340, 480, PageRotation::Deg90)
        .unwrap();
    assert_eq!(rotated[0], PixelRect::new(190, 40, 310, 140));
}

#[test]
fn form_text_remains_visible_in_a_zoomed_tile() {
    let doc = photo_and_labels();
    let full = doc
        .render_page(&RenderPageRequest::at_scale(1, 4.0))
        .unwrap();
    let tile = doc
        .render_tile(&RenderTileRequest::new(1, 4.0, 348, 308, 400, 64))
        .unwrap();
    let crop = image::imageops::crop_imm(&full.image, 348, 308, 400, 64).to_image();
    let ink = |img: &image::RgbaImage| img.pixels().filter(|p| p[0] < 100).count();
    assert!(ink(&crop) > 300);
    assert!(ink(&tile.image).abs_diff(ink(&crop)) < 32);
    let mut night = theme("pure_black");
    let dark = doc
        .render_page_themed(&RenderPageRequest::at_scale(1, 4.0), &night)
        .unwrap();
    night.preserve_images = false;
    let normal = apply_theme_to_image(&crop, &night, &[]);
    assert!(
        image::imageops::crop_imm(&dark.image, 348, 308, 400, 64).to_image() == normal,
        "a form field is not part of the image mask"
    );
}

#[test]
fn clipped_and_transparent_image_margins_leave_text_and_paper_alone() {
    let doc = photo_and_labels();
    let req = RenderPageRequest::at_scale(1, 2.0);
    let raw = doc.render_page(&req).unwrap();
    let text = doc.extract_plain_text(1).unwrap();
    assert_eq!(text.matches("Milk Tea 123").count(), 2);
    for id in ["pure_black", "night_color", "parchment"] {
        let opts = theme(id);
        let result = doc.render_page_themed(&req, &opts).unwrap();
        let normal_paper = apply_theme_to_image(&raw.image, &opts, &[]);
        let protected = apply_theme_to_image(&raw.image, &opts, &raw.image_rects);
        for y in [90, 250] {
            assert_eq!(result.image.get_pixel(80, y), protected.get_pixel(80, y));
            assert_ne!(result.image.get_pixel(80, y), normal_paper.get_pixel(80, y));
            let mut ink = 0;
            for row in y - 24..y + 24 {
                for x in 168..432 {
                    ink += usize::from(raw.image.get_pixel(x, row)[0] < 100);
                    assert_eq!(
                        result.image.get_pixel(x, row),
                        normal_paper.get_pixel(x, row),
                        "{id}: image mask leaked onto the label at ({x}, {row})",
                    );
                }
            }
            assert!(ink > 100);
        }
    }
    assert_eq!(doc.extract_plain_text(1).unwrap(), text);
    assert_eq!(doc.render_page(&req).unwrap().image, raw.image);
    assert_eq!(
        doc.render_page_themed(&req, &theme("original"))
            .unwrap()
            .image,
        raw.image
    );
    let mut disabled = theme("pure_black");
    disabled.preserve_images = false;
    assert_eq!(
        doc.render_page_themed(&req, &disabled).unwrap().image,
        apply_theme_to_image(&raw.image, &disabled, &[]),
    );
}

#[test]
fn image_preservation_matches_offset_tiles_at_every_view_rotation() {
    let doc = photo_and_labels();
    let opts = theme("pure_black");
    for rotation in [
        PageRotation::Deg0,
        PageRotation::Deg90,
        PageRotation::Deg180,
        PageRotation::Deg270,
    ] {
        let full = doc
            .render_page_themed(
                &RenderPageRequest::at_scale(1, 2.0).with_rotation(rotation),
                &opts,
            )
            .unwrap();
        let tile = doc
            .render_tile_themed(
                &RenderTileRequest::new(1, 2.0, 37, 29, 259, 279).with_rotation(rotation),
                &opts,
            )
            .unwrap();
        let crop = image::imageops::crop_imm(&full.image, 37, 29, 259, 279).to_image();
        let delta: u64 = crop
            .as_raw()
            .iter()
            .zip(tile.image.as_raw())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        assert!(delta < crop.as_raw().len() as u64, "{rotation:?}: {delta}");
    }
}
