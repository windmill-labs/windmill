//! Image files handed to the model, over MCP or the chat: a file within the limits as it is, a file past
//! them as a JPEG copy, and why an image is left out. Which results are images is `runs.rs`'s.

use std::time::Duration;

use tokio::sync::{Semaphore, SemaphorePermit};

use super::ToolImage;

/// The largest image handed to the model, in bytes. Its base64 is at most 5,000,000
/// characters: the 5 MB per image that Claude takes on Amazon Bedrock, the lowest of its
/// platforms (the Claude API takes 10 MB).
pub(super) const MAX_IMAGE_BYTES: usize = 3_750_000;
/// The longest side of the JPEG copy handed for an image past either limit: the most Claude
/// reads, which scales a larger image down itself.
const COPY_SIDE: u32 = 2576;
pub(super) const MODEL_FIT: Fit = Fit { max_bytes: MAX_IMAGE_BYTES, copy_side: COPY_SIDE };
/// The largest file read to be copied, and its base64 in characters.
pub(super) const MAX_SOURCE_BYTES: usize = 30_000_000;
pub(super) const MAX_SOURCE_CHARS: usize = MAX_SOURCE_BYTES / 3 * 4;

/// What an image handed on must fit in: as it is, within `max_bytes` and `MAX_IMAGE_SIDE`;
/// past either, as a JPEG copy at most `copy_side` on its longest side, within `max_bytes`.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "mcp"), allow(dead_code))]
pub(super) struct Fit {
    pub max_bytes: usize,
    pub copy_side: u32,
}

/// A server reads this many images or PDFs at once, from the read of a file to the end of
/// its copy or parse: each holds its file, up to 30 MB, and decoding the largest image peaks
/// at about 200 MB. A call that waits longer than `READ_WAIT` leaves its file out rather than
/// queue.
static READ_SLOTS: Semaphore = Semaphore::const_new(2);
const READ_WAIT: Duration = Duration::from_secs(5);

pub(super) type ReadSlot = SemaphorePermit<'static>;

pub(super) async fn read_slot() -> Result<ReadSlot, Unattached> {
    match tokio::time::timeout(READ_WAIT, READ_SLOTS.acquire()).await {
        Ok(Ok(slot)) => Ok(slot),
        _ => Err(Unattached {
            key: "busy",
            why: "the server is busy reading other files, call the tool again".to_string(),
        }),
    }
}

/// An image as the model is handed it, and for a file past the limits, the copy it is.
#[cfg_attr(not(feature = "mcp"), allow(dead_code))]
pub(super) struct Attachment {
    pub image: ToolImage,
    pub copy: Option<ImageCopy>,
}

/// A JPEG copy's sides, and the file's it stands for, as viewers show them.
#[cfg_attr(not(feature = "mcp"), allow(dead_code))]
#[derive(Debug, PartialEq)]
pub(super) struct ImageCopy {
    pub width: u32,
    pub height: u32,
    pub of_width: u32,
    pub of_height: u32,
    pub of_bytes: usize,
    pub of_mime_type: &'static str,
}

impl std::fmt::Display for ImageCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { width, height, of_width, of_height, .. } = self;
        write!(
            f,
            "a {width}x{height} JPEG copy of the {of_width}x{of_height} px file"
        )
    }
}

/// Why an image is left out of an answer: what the model reads, and the `feature_usage`
/// key it counts under.
#[derive(Debug)]
pub(super) struct Unattached {
    pub key: &'static str,
    pub why: String,
}

pub(super) fn too_large() -> Unattached {
    let why = format!("larger than {} MB", MAX_SOURCE_BYTES as f64 / 1e6);
    Unattached { key: "too_large", why }
}

pub(super) fn not_image(why: &str) -> Unattached {
    Unattached { key: "not_image", why: why.to_string() }
}

pub(super) fn unreadable(why: String) -> Unattached {
    Unattached { key: "unreadable", why }
}

/// An image of a result's base64, `slot` held when its read took one.
pub(super) async fn decode_inline_image(
    data: &str,
    slot: Option<ReadSlot>,
    fit: Fit,
) -> Result<Attachment, Unattached> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
    use base64::Engine;
    let data: String = data.chars().filter(|c| !matches!(c, '\n' | '\r')).collect();
    let bytes = STANDARD
        .decode(&data)
        .or_else(|_| STANDARD_NO_PAD.decode(&data))
        .map_err(|_| not_image("its content is not base64"))?;
    image_from_bytes(bytes, slot, fit).await
}

/// A file within the limits as it is, a file past them as a JPEG copy, made holding `slot`,
/// or one taken here. The header is read first, so an image already in the result and within
/// the limits never waits for another's copy.
#[cfg(feature = "mcp")]
pub(super) async fn image_from_bytes(
    bytes: Vec<u8>,
    slot: Option<ReadSlot>,
    fit: Fit,
) -> Result<Attachment, Unattached> {
    let (bytes, format, as_is) = blocking(move || {
        let format = image_format(&bytes)?;
        let as_is = image_as_is(&bytes, format, fit)?;
        Ok((bytes, format, as_is))
    })
    .await?;
    if let Some(attachment) = as_is {
        return Ok(attachment);
    }
    let slot = match slot {
        Some(slot) => slot,
        None => read_slot().await?,
    };
    blocking(move || {
        // Held until the decoding ends, also when the answer is no longer awaited.
        let _slot = slot;
        image_copy(&bytes, format, fit)
    })
    .await
}

/// The image crates are built only with `windmill-api/mcp`, which the Windows build
/// (`ee_windows`) leaves out.
#[cfg(not(feature = "mcp"))]
pub(super) async fn image_from_bytes(
    _bytes: Vec<u8>,
    _slot: Option<ReadSlot>,
    _fit: Fit,
) -> Result<Attachment, Unattached> {
    Err(unreadable(
        "this server was built without image support".to_string(),
    ))
}

/// The widest or tallest image handed to the model: the Claude API refuses a larger one, and
/// with it the whole request.
#[cfg(feature = "mcp")]
const MAX_IMAGE_SIDE: u32 = 8000;
/// The most memory an image copied takes decoded: a 6000x4000 RGBA image, or a 42 MP photo.
#[cfg(feature = "mcp")]
const MAX_DECODED_BYTES: u64 = 128_000_000;
/// The most a decoder allocates besides the pixels, for the file's metadata mostly. A PNG's
/// color profile is compressed, and the decoder's default allowance (512 MiB) lets a file of
/// a few hundred KB inflate it to hundreds of MB.
#[cfg(feature = "mcp")]
const MAX_METADATA_BYTES: u64 = 16_000_000;

/// A file's type, read from its bytes: the key or extension only says an image is worth
/// reading, and a provider can refuse the whole request for an image whose bytes are not the
/// type it is sent as.
#[cfg(feature = "mcp")]
fn image_format(bytes: &[u8]) -> Result<image::ImageFormat, Unattached> {
    use image::ImageFormat;
    image::guess_format(bytes)
        .ok()
        .filter(|format| {
            matches!(
                format,
                ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
            )
        })
        .ok_or_else(|| not_image("not a PNG, JPEG, GIF or WebP file"))
}

/// The file itself, when it is within the limits.
#[cfg(feature = "mcp")]
fn image_as_is(
    bytes: &[u8],
    format: image::ImageFormat,
    fit: Fit,
) -> Result<Option<Attachment>, Unattached> {
    use base64::Engine;
    let (width, height) = image_reader(bytes, format)
        .into_dimensions()
        .map_err(|_| not_image("its width and height cannot be read"))?;
    if bytes.len() > fit.max_bytes || width.max(height) > MAX_IMAGE_SIDE {
        return Ok(None);
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let image = ToolImage { data, mime_type: format.to_mime_type() };
    Ok(Some(Attachment { image, copy: None }))
}

/// Work that takes CPU time, run off the async threads. A decoder that panics leaves the
/// image out.
#[cfg(feature = "mcp")]
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Unattached> + Send + 'static,
) -> Result<T, Unattached> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(not_image("it cannot be decoded")))
}

/// A reader whose decoder allocates at most `MAX_METADATA_BYTES` besides the pixels.
#[cfg(feature = "mcp")]
fn image_reader(
    bytes: &[u8],
    format: image::ImageFormat,
) -> image::ImageReader<std::io::Cursor<&[u8]>> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_METADATA_BYTES);
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.limits(limits);
    reader
}

/// A JPEG copy of an image, at most `fit.copy_side` on its longest side and its quality
/// lowered until it is within `fit.max_bytes`, then smaller: noise or a dense photo can stay
/// past it even at quality 30.
#[cfg(feature = "mcp")]
fn image_copy(
    bytes: &[u8],
    format: image::ImageFormat,
    fit: Fit,
) -> Result<Attachment, Unattached> {
    use base64::Engine;
    use image::codecs::jpeg::JpegEncoder;
    use image::metadata::Orientation;
    use image::{DynamicImage, ImageDecoder};
    let undecodable =
        |error: image::ImageError| not_image(&format!("it cannot be decoded: {error}"));
    let mut decoder = image_reader(bytes, format)
        .into_decoder()
        .map_err(undecodable)?;
    let (mut width, mut height) = decoder.dimensions();
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        let why = format!("{width}x{height} px, too large to decode");
        return Err(Unattached { key: "too_large", why });
    }
    let orientation = match format {
        image::ImageFormat::WebP => webp_orientation(bytes),
        _ => decoder.orientation().ok(),
    }
    .unwrap_or(Orientation::NoTransforms);
    let source = DynamicImage::from_decoder(decoder).map_err(undecodable)?;
    let longest = width.max(height);
    if matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    ) {
        (width, height) = (height, width);
    }
    let first = longest.min(fit.copy_side);
    for side in [first, first * 3 / 4, first / 2] {
        let mut pixels = match longest > side {
            true => source.thumbnail(side, side),
            false => source.clone(),
        };
        // The copy keeps no EXIF data, so a photo taken sideways is turned as viewers show it.
        pixels.apply_orientation(orientation);
        let pixels = over_white(pixels);
        for quality in [85, 70, 50, 30] {
            let mut jpeg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode_image(&pixels)
                .map_err(|error| unreadable(format!("its copy cannot be encoded: {error}")))?;
            if jpeg.len() <= fit.max_bytes {
                let data = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                let (copy_width, copy_height) = pixels.dimensions();
                let copy = ImageCopy {
                    width: copy_width,
                    height: copy_height,
                    of_width: width,
                    of_height: height,
                    of_bytes: bytes.len(),
                    of_mime_type: format.to_mime_type(),
                };
                let image = ToolImage { data, mime_type: "image/jpeg" };
                return Ok(Attachment { image, copy: Some(copy) });
            }
        }
    }
    let why = format!(
        "larger than {} MB even as a JPEG copy",
        fit.max_bytes as f64 / 1e6
    );
    Err(Unattached { key: "too_large", why })
}

/// A WebP's orientation, from its EXIF chunk. image's WebP decoder ignores `max_alloc`, and
/// allocates an EXIF chunk at the length its header declares, up to 4 GB, before reading it,
/// so the chunk is read through image-webp with the metadata limit.
#[cfg(feature = "mcp")]
fn webp_orientation(bytes: &[u8]) -> Option<image::metadata::Orientation> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    decoder.set_memory_limit(MAX_METADATA_BYTES as usize);
    image::metadata::Orientation::from_exif_chunk(&decoder.exif_metadata().ok()??)
}

/// An image's pixels as RGB, its transparent parts over white: a JPEG keeps no transparency,
/// and the color under it is often black, the color of the text drawn on it.
#[cfg(feature = "mcp")]
fn over_white(pixels: image::DynamicImage) -> image::RgbImage {
    if !pixels.has_alpha() {
        return pixels.into_rgb8();
    }
    let rgba = pixels.into_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
        let over = |c: u32| ((c * a + 255 * (255 - a)) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

#[cfg(all(test, feature = "mcp"))]
mod tests {
    use super::*;

    /// A black JPEG of `width` x `height`.
    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut file = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut file)
            .encode_image(&image::RgbImage::new(width, height))
            .unwrap();
        file
    }

    fn decoded(attachment: &Attachment) -> image::DynamicImage {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&attachment.image.data)
            .unwrap();
        image::load_from_memory(&bytes).unwrap()
    }

    #[tokio::test]
    async fn an_image_within_the_limits_is_sent_as_the_type_its_bytes_are() {
        use base64::Engine;
        // A `{"png": ...}` holding a JPEG goes out as one, unchanged but for its line breaks.
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg(3, 2));
        let wrapped = format!("{}\n{}", &data[..8], &data[8..]);
        let sent = decode_inline_image(&wrapped, None, MODEL_FIT)
            .await
            .unwrap();
        assert_eq!(
            (sent.image.mime_type, sent.image.data.as_str(), sent.copy),
            ("image/jpeg", data.as_str(), None)
        );
        let page = decode_inline_image("PGh0bWw+", None, MODEL_FIT).await;
        assert!(matches!(page, Err(Unattached { key: "not_image", .. })));
    }

    #[tokio::test]
    async fn an_image_past_the_limits_is_sent_as_a_jpeg_copy() {
        // EXIF orientation 6, a photo taken sideways: the copy is turned as viewers show it.
        let exif = b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let file = jpeg(9000, 10);
        let sideways = [&file[..2], exif.as_slice(), &file[2..]].concat();
        let sent = image_from_bytes(sideways.clone(), None, MODEL_FIT)
            .await
            .unwrap();
        assert_eq!(
            sent.copy.as_ref().map(ToString::to_string).as_deref(),
            Some("a 3x2576 JPEG copy of the 10x9000 px file")
        );
        let copy = decoded(&sent);
        assert_eq!(
            (sent.image.mime_type, copy.width(), copy.height()),
            ("image/jpeg", 3, 2576)
        );
        // A smaller fit gets a smaller copy.
        let fit = Fit { copy_side: 1600, ..MODEL_FIT };
        let drawn = decoded(&image_from_bytes(sideways, None, fit).await.unwrap());
        assert_eq!(drawn.height(), 1600);

        // Transparent parts are drawn over white.
        let mut png = Vec::new();
        image::RgbaImage::new(9000, 2)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let copy = decoded(&image_from_bytes(png, None, MODEL_FIT).await.unwrap()).to_rgb8();
        assert!(copy.pixels().all(|pixel| pixel.0.iter().all(|&c| c > 250)));

        // An image too large to decode is refused from its header: a 10000x10000 GIF.
        let gif = b"GIF89a\x10\x27\x10\x27\0\0\0,\0\0\0\0\x10\x27\x10\x27\0\x02\x02\x44\x01\0;";
        let refused = image_from_bytes(gif.to_vec(), None, MODEL_FIT).await;
        assert!(matches!(refused, Err(Unattached { key: "too_large", .. })));
    }

    #[test]
    fn a_copy_still_too_large_at_the_lowest_quality_is_made_smaller() {
        use image::codecs::jpeg::JpegEncoder;
        // Noise keeps a JPEG large at any quality.
        let noise = image::RgbImage::from_fn(400, 400, |x, y| {
            let v = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503))
                .wrapping_mul(2_246_822_519);
            image::Rgb([(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8])
        });
        let mut png = Vec::new();
        noise
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut full_size = Vec::new();
        JpegEncoder::new_with_quality(&mut full_size, 30)
            .encode_image(&noise)
            .unwrap();
        let fit = Fit { max_bytes: full_size.len() / 2, copy_side: 400 };
        let copy = decoded(&image_copy(&png, image::ImageFormat::Png, fit).unwrap());
        assert!(copy.width() < 400, "{}", copy.width());
    }

    #[test]
    fn a_color_profile_past_the_metadata_limit_is_dropped() {
        use image::{ImageDecoder, ImageEncoder};
        let mut png = Vec::new();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder
            .set_icc_profile(vec![0; MAX_METADATA_BYTES as usize + 1])
            .unwrap();
        encoder
            .write_image(&[0; 3], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut decoder = image_reader(&png, image::ImageFormat::Png)
            .into_decoder()
            .unwrap();
        assert_eq!(decoder.icc_profile().unwrap(), None);
    }

    #[test]
    fn a_webp_exif_chunk_past_the_metadata_limit_is_not_read() {
        use image::ImageEncoder;
        // EXIF orientation 6: viewers turn the image a quarter turn clockwise.
        let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        let copy = |exif: &[u8]| {
            let mut webp = Vec::new();
            let mut encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut webp);
            encoder.set_exif_metadata(exif.to_vec()).unwrap();
            encoder
                .write_image(&[0; 6], 2, 1, image::ExtendedColorType::Rgb8)
                .unwrap();
            image_copy(&webp, image::ImageFormat::WebP, MODEL_FIT)
                .unwrap()
                .copy
                .unwrap()
                .to_string()
        };
        assert_eq!(copy(&exif), "a 1x2 JPEG copy of the 1x2 px file");
        exif.resize(MAX_METADATA_BYTES as usize + 1, 0);
        assert_eq!(copy(&exif), "a 2x1 JPEG copy of the 2x1 px file");
    }
}
