//! Decoding within limits and re-encoding without metadata (REQ-051 U-2,
//! U-3, V-1). Pure: bytes in, bytes out.
use super::{AttachError, MAX_SIDE, Mime, Stored, THUMB_BYTES, THUMB_SIDE, check_dimensions};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};
use std::io::Cursor;

/// Memory the decoder may allocate for one image.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;

/// A re-encoded image: only its pixels, no metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    pub mime: Stored,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

fn format_of(mime: Mime) -> ImageFormat {
    match mime {
        Mime::Png => ImageFormat::Png,
        Mime::Jpeg => ImageFormat::Jpeg,
        Mime::Gif => ImageFormat::Gif,
        Mime::Webp => ImageFormat::WebP,
    }
}
fn type_name(mime: Mime) -> &'static str {
    match mime {
        Mime::Png => "PNG",
        Mime::Jpeg => "JPEG",
        Mime::Gif => "GIF",
        Mime::Webp => "WebP",
    }
}
fn decode_error(e: impl std::fmt::Display) -> AttachError {
    AttachError::Decode(e.to_string())
}
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    limits
}
fn reader(bytes: &[u8], mime: Mime) -> Result<ImageReader<Cursor<&[u8]>>, AttachError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(decode_error)?;
    if reader.format() != Some(format_of(mime)) {
        return Err(AttachError::WrongType(type_name(mime)));
    }
    reader.limits(limits());
    Ok(reader)
}

/// The image's dimensions from its header, checked against the limits
/// before any pixel is decoded (AC-4).
pub fn dimensions(bytes: &[u8], mime: Mime) -> Result<(u32, u32), AttachError> {
    let (width, height) = reader(bytes, mime)?
        .into_dimensions()
        .map_err(|e| match e {
            image::ImageError::Limits(_) => AttachError::Side,
            other => decode_error(other),
        })?;
    check_dimensions(width, height)?;
    Ok((width, height))
}

/// Decodes the first frame within the limits, turned as its EXIF
/// orientation says (the orientation goes with the metadata).
pub fn decode(bytes: &[u8], mime: Mime) -> Result<DynamicImage, AttachError> {
    dimensions(bytes, mime)?;
    let mut decoder = reader(bytes, mime)?.into_decoder().map_err(decode_error)?;
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn png(image: &DynamicImage) -> Result<Vec<u8>, AttachError> {
    let mut out = Vec::new();
    image
        .write_with_encoder(PngEncoder::new(&mut out))
        .map_err(decode_error)?;
    Ok(out)
}
fn jpeg(image: &DynamicImage, quality: u8) -> Result<Vec<u8>, AttachError> {
    let flat = match image {
        DynamicImage::ImageLuma8(_) | DynamicImage::ImageRgb8(_) => image.clone(),
        other => DynamicImage::ImageRgb8(flatten(other)),
    };
    let mut out = Vec::new();
    flat.write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality))
        .map_err(decode_error)?;
    Ok(out)
}
/// RGB on a white background, for JPEG, which has no alpha.
fn flatten(image: &DynamicImage) -> image::RgbImage {
    let rgba = image.to_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((u16::from(c) * u16::from(a) + 255 * (255 - u16::from(a))) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

/// The stored copy: PNG for PNG, GIF (first frame) and WebP; JPEG at
/// quality 90 for JPEG. Only re-encoded pixels, so no EXIF survives.
pub fn reencode(bytes: &[u8], mime: Mime) -> Result<Encoded, AttachError> {
    let image = decode(bytes, mime)?;
    let stored = mime.stored();
    let bytes = match stored {
        Stored::Png => png(&image)?,
        Stored::Jpeg => jpeg(&image, 90)?,
    };
    Ok(Encoded {
        mime: stored,
        width: image.width(),
        height: image.height(),
        bytes,
    })
}

/// A JPEG thumbnail of a stored image: at most `THUMB_SIDE` pixels per side
/// and `THUMB_BYTES` bytes, lowering the quality until it fits.
pub fn thumbnail(stored: &[u8], mime: Stored) -> Result<Encoded, AttachError> {
    thumbnail_within(stored, mime, THUMB_BYTES)
}
/// A thumbnail of at most `max_bytes`: the quality is lowered first, then
/// the side halved, until it fits.
pub(super) fn thumbnail_within(
    stored: &[u8],
    mime: Stored,
    max_bytes: usize,
) -> Result<Encoded, AttachError> {
    let image = image::load_from_memory_with_format(
        stored,
        match mime {
            Stored::Png => ImageFormat::Png,
            Stored::Jpeg => ImageFormat::Jpeg,
        },
    )
    .map_err(decode_error)?;
    let mut small = if image.width() > THUMB_SIDE || image.height() > THUMB_SIDE {
        image.thumbnail(THUMB_SIDE, THUMB_SIDE)
    } else {
        image
    };
    loop {
        for quality in [75, 65, 55, 45, 35, 25, 15] {
            let bytes = jpeg(&small, quality)?;
            if bytes.len() <= max_bytes {
                return Ok(Encoded {
                    mime: Stored::Jpeg,
                    width: small.width(),
                    height: small.height(),
                    bytes,
                });
            }
        }
        if small.width() <= 1 && small.height() <= 1 {
            return Err(AttachError::Decode("no thumbnail fits".into()));
        }
        small = small.thumbnail((small.width() / 2).max(1), (small.height() / 2).max(1));
    }
}
