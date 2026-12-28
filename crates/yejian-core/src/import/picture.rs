//! Pictures keep their original data: JPEG streams are embedded as they are, the other
//! formats losslessly, and SVG stays vector.

use std::sync::Arc;

use image::metadata::Orientation;
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use krilla::geom::{Rect, Size, Transform};
use krilla::image::Image;
use krilla::surface::Surface;
use krilla_svg::{SurfaceExt, SvgSettings};

use super::typeset::{MAX_PAGE_PT, draw_image};
use crate::error::{ImportErrorKind, Result, YejianError};

const MAX_SIDE: u32 = 60_000;
const MAX_PIXELS: u64 = 400_000_000;

#[derive(Clone)]
enum Source {
    Pixels(Image, Orientation),
    Vector(Arc<usvg::Tree>),
}

#[derive(Clone)]
pub(super) struct Picture {
    source: Source,
    /// Upright size in CSS pixels.
    pub width: f32,
    pub height: f32,
}

fn bad(kind: ImportErrorKind, reason: impl std::fmt::Display) -> YejianError {
    YejianError::import_with_detail(kind, reason.to_string())
}

fn from_image_error(err: image::ImageError) -> YejianError {
    let kind = match err {
        image::ImageError::Limits(_) => ImportErrorKind::OversizedImage,
        _ => ImportErrorKind::InvalidImage,
    };
    bad(kind, err)
}

impl Picture {
    pub fn load(bytes: &[u8]) -> Result<Self> {
        if super::looks_like_svg(bytes) {
            return Self::svg(bytes);
        }
        let format = match image::guess_format(bytes) {
            Ok(format) => format,
            // A long comment can push the root element past the part that was sniffed.
            Err(_) if bytes.windows(4).any(|w| w == b"<svg") => return Self::svg(bytes),
            Err(e) => return Err(from_image_error(e)),
        };
        let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_PIXELS * 4);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(from_image_error)?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 {
            return Err(bad(
                ImportErrorKind::InvalidImage,
                format!("picture size {w} × {h}"),
            ));
        }
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(bad(
                ImportErrorKind::OversizedImage,
                format!("picture size {w} × {h}"),
            ));
        }
        let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let data = || bytes.to_vec().into();
        let direct = match format {
            ImageFormat::Jpeg => Image::from_jpeg(data(), true),
            ImageFormat::Png => Image::from_png(data(), true),
            ImageFormat::Gif => Image::from_gif(data(), true),
            ImageFormat::WebP => Image::from_webp(data(), true),
            _ => Err("decode".into()),
        };
        let image = match direct {
            Ok(image) => image,
            Err(_) => {
                let rgba = image::DynamicImage::from_decoder(decoder)
                    .map_err(from_image_error)?
                    .into_rgba8();
                Image::from_rgba8(rgba.into_raw(), w, h)
            }
        };
        let turned = matches!(
            turn,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        let (w, h) = if turned { (h, w) } else { (w, h) };
        Ok(Self {
            source: Source::Pixels(image, turn),
            width: w as f32,
            height: h as f32,
        })
    }

    pub fn svg(bytes: &[u8]) -> Result<Self> {
        let mut options = usvg::Options {
            fontdb: super::fonts::svg_fonts(),
            font_family: "Yejian Serif".into(),
            ..usvg::Options::default()
        };
        // Never let a drawing read other files. Embedded data: pictures still work.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_data(bytes, &options)
            .map_err(|e| bad(ImportErrorKind::InvalidImage, e))?;
        let size = tree.size();
        Ok(Self {
            width: size.width(),
            height: size.height(),
            source: Source::Vector(Arc::new(tree)),
        })
    }

    /// Natural size in points, reduced to fit.
    pub fn fit(&self, max_w: f32, max_h: f32) -> (f32, f32) {
        let (w, h) = (self.width * 0.75, self.height * 0.75);
        let k = (max_w / w).min(max_h / h).min(1.0);
        (w * k, h * k)
    }

    /// The largest size with these proportions inside the box.
    pub fn fill(&self, max_w: f32, max_h: f32) -> (f32, f32) {
        let k = (max_w / self.width).min(max_h / self.height);
        (self.width * k, self.height * k)
    }

    /// Page size for a picture on its own page. Pixels are independent of it.
    pub fn page(&self, comic: bool) -> (f32, f32) {
        let ratio = self.height / self.width;
        if let (Source::Vector(_), false) = (&self.source, comic) {
            let k = (0.75_f32)
                .max(200.0 / self.width.max(self.height))
                .min(1684.0 / self.width.max(self.height));
            return ((self.width * k).max(3.0), (self.height * k).max(3.0));
        }
        let (w, h) = if ratio > 2.2 {
            // A long strip keeps a readable width.
            (595.0, 595.0 * ratio)
        } else if comic || ratio > 1.0 {
            // Equal heights line up single pages with double spreads.
            (842.0 / ratio, 842.0)
        } else {
            (842.0, 842.0 * ratio)
        };
        let k = (MAX_PAGE_PT / w.max(h)).min(1.0);
        ((w * k).max(3.0), (h * k).max(3.0))
    }

    pub fn draw(&self, surface: &mut Surface<'_>, r: Rect) {
        match &self.source {
            Source::Pixels(image, turn) => draw_image(surface, image, r, *turn),
            Source::Vector(tree) => {
                if let Some(size) = Size::from_wh(r.width(), r.height()) {
                    surface.push_transform(&Transform::from_translate(r.left(), r.top()));
                    surface.draw_svg(tree, size, SvgSettings::default());
                    surface.pop();
                }
            }
        }
    }
}
