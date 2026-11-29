use super::*;
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;

fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).unwrap();
    out.into_inner()
}
fn pattern(width: u32, height: u32) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (x * 7) as u8,
            (y * 13) as u8,
            ((x + y) * 3) as u8,
            255 - (x as u8),
        ])
    }))
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
/// A small PNG whose header declares `width` x `height`.
fn declaring(width: u32, height: u32) -> Vec<u8> {
    let mut png = encode(&pattern(1, 1), ImageFormat::Png);
    // Signature (8), IHDR length (4), "IHDR" (4), width, height ...
    png[16..20].copy_from_slice(&width.to_be_bytes());
    png[20..24].copy_from_slice(&height.to_be_bytes());
    let crc = crc32(&png[12..29]);
    png[29..33].copy_from_slice(&crc.to_be_bytes());
    png
}
/// A JPEG with an APP1 EXIF segment holding a GPS latitude.
fn jpeg_with_gps() -> Vec<u8> {
    let jpeg = encode(
        &DynamicImage::ImageRgb8(pattern(32, 24).to_rgb8()),
        ImageFormat::Jpeg,
    );
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM\0\x2a\0\0\0\x08");
    // IFD0: one entry, GPSInfo (0x8825) -> offset 26.
    tiff.extend_from_slice(&[0, 1, 0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 26, 0, 0, 0, 0]);
    // GPS IFD: GPSLatitudeRef (1) = "N".
    tiff.extend_from_slice(&[0, 1, 0, 1, 0, 2, 0, 0, 0, 2, b'N', 0, 0, 0, 0, 0, 0, 0]);
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xff, 0xe1]);
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&jpeg[2..]);
    out
}
fn has_segment(jpeg: &[u8], marker: u8) -> bool {
    jpeg.windows(2).any(|w| w == [0xff, marker])
}
fn upload(size: u64) -> Upload {
    Upload {
        id: Uuid::nil(),
        client: Client::Admin,
        client_id: None,
        name: "a.png".into(),
        mime: Mime::Png,
        size,
        sha256: [0; 32],
        begun_at: 100,
        received: BTreeMap::new(),
    }
}
fn record(client: Client) -> Record {
    Record {
        mime: Stored::Png,
        width: 4,
        height: 3,
        bytes: 900,
        thumb_bytes: 100,
        thumb_width: 4,
        thumb_height: 3,
        name: "a.png".into(),
        client,
        created_at: 1_000,
        message_ids: Vec::new(),
        sent_at: None,
        deleted_ids: Vec::new(),
        removed: None,
        removed_at: None,
    }
}

/* REQ-051: AC-1: The type, size, pixel and side limits refuse the first
value outside each with the limit named. */
#[test]
fn refuses_the_first_value_outside_each_limit() {
    assert_eq!(check_declared("image/png", MAX_BYTES), Ok(Mime::Png));
    assert_eq!(
        check_declared("image/png", MAX_BYTES + 1),
        Err(AttachError::TooLarge)
    );
    assert_eq!(check_declared("image/png", 0), Err(AttachError::Empty));
    for mime in ["image/heic", "image/svg+xml", "text/plain", "", "IMAGE/PNG"] {
        assert_eq!(check_declared(mime, 10), Err(AttachError::Type), "{mime}");
    }
    for mime in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
        assert!(check_declared(mime, 10).is_ok(), "{mime}");
    }
    assert_eq!(check_dimensions(MAX_SIDE, 4_882), Ok(()));
    assert_eq!(check_dimensions(MAX_SIDE + 1, 1), Err(AttachError::Side));
    assert_eq!(check_dimensions(1, MAX_SIDE + 1), Err(AttachError::Side));
    assert_eq!(check_dimensions(8_000, 5_000), Ok(()));
    assert_eq!(check_dimensions(8_000, 5_001), Err(AttachError::Pixels));
    assert_eq!(check_dimensions(0, 5), Err(AttachError::Empty));
    assert!(AttachError::TooLarge.to_string().contains("10 MiB"));
    assert!(AttachError::Side.to_string().contains("8192"));
    assert!(AttachError::Pixels.to_string().contains("40 megapixels"));
}

/* REQ-051: AC-1: A SHA-256 is 64 hexadecimal characters; anything else is
refused. */
#[test]
fn parses_a_sha256_in_hex() {
    let hex = "00ff".repeat(16);
    let digest = parse_digest(&hex).unwrap();
    assert_eq!(&digest[..2], &[0x00, 0xff]);
    assert_eq!(parse_digest(&hex.to_uppercase()), Ok(digest));
    for bad in ["", "00", &"g".repeat(64), &"0".repeat(63), &"0".repeat(65)] {
        assert_eq!(parse_digest(bad), Err(AttachError::Digest), "{bad}");
    }
}

/* REQ-051: AC-1: A file whose bytes are of another type than declared is
refused, before its pixels are read. */
#[test]
fn refuses_bytes_of_another_type() {
    let png = encode(&pattern(4, 4), ImageFormat::Png);
    assert_eq!(
        codec::reencode(&png, Mime::Jpeg),
        Err(AttachError::WrongType("JPEG"))
    );
    assert_eq!(
        codec::reencode(b"not an image", Mime::Png),
        Err(AttachError::WrongType("PNG"))
    );
    assert!(matches!(
        codec::reencode(&png[..png.len() / 2], Mime::Png),
        Err(AttachError::Decode(_))
    ));
}

/* REQ-051: AC-4: A decompression bomb (a small PNG declaring 30000x30000)
is refused from its header, before its pixels are decoded. */
#[test]
fn refuses_a_decompression_bomb_from_its_header() {
    let bomb = declaring(30_000, 30_000);
    assert!(bomb.len() < 200);
    assert_eq!(codec::dimensions(&bomb, Mime::Png), Err(AttachError::Side));
    assert_eq!(codec::reencode(&bomb, Mime::Png), Err(AttachError::Side));
    // Within the side limit but over the pixel limit.
    assert_eq!(
        codec::reencode(&declaring(8_000, 8_000), Mime::Png),
        Err(AttachError::Pixels)
    );
}

/* REQ-051: AC-2: A re-encoded PNG keeps its dimensions and pixels. */
#[test]
fn a_reencoded_png_keeps_its_pixels() {
    let original = pattern(37, 23);
    let encoded = codec::reencode(&encode(&original, ImageFormat::Png), Mime::Png).unwrap();
    assert_eq!(
        (encoded.mime, encoded.width, encoded.height),
        (Stored::Png, 37, 23)
    );
    let decoded = image::load_from_memory_with_format(&encoded.bytes, ImageFormat::Png).unwrap();
    assert_eq!(decoded.to_rgba8(), original.to_rgba8());
}

/* REQ-051: AC-2: A re-encoded JPEG keeps its dimensions and carries no EXIF
or other metadata: its GPS tag is gone. */
#[test]
fn a_reencoded_jpeg_carries_no_metadata() {
    let source = jpeg_with_gps();
    assert!(has_segment(&source, 0xe1));
    assert!(source.windows(4).any(|w| w == b"Exif"));
    let encoded = codec::reencode(&source, Mime::Jpeg).unwrap();
    assert_eq!(
        (encoded.mime, encoded.width, encoded.height),
        (Stored::Jpeg, 32, 24)
    );
    assert!(!has_segment(&encoded.bytes, 0xe1), "APP1 kept");
    assert!(!encoded.bytes.windows(4).any(|w| w == b"Exif"));
    image::load_from_memory_with_format(&encoded.bytes, ImageFormat::Jpeg).unwrap();
}

/* REQ-051: AC-2: An animated GIF is stored as the PNG of its first frame,
and a WebP as a PNG with its pixels. */
#[test]
fn gif_and_webp_become_png() {
    use image::{Delay, Frame, codecs::gif::GifEncoder};
    let first = RgbaImage::from_pixel(6, 5, image::Rgba([200, 10, 10, 255]));
    let second = RgbaImage::from_pixel(6, 5, image::Rgba([10, 10, 200, 255]));
    let mut gif = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut gif);
        encoder
            .encode_frames([
                Frame::from_parts(first.clone(), 0, 0, Delay::from_numer_denom_ms(100, 1)),
                Frame::from_parts(second, 0, 0, Delay::from_numer_denom_ms(100, 1)),
            ])
            .unwrap();
    }
    let encoded = codec::reencode(&gif, Mime::Gif).unwrap();
    assert_eq!(
        (encoded.mime, encoded.width, encoded.height),
        (Stored::Png, 6, 5)
    );
    let decoded = image::load_from_memory_with_format(&encoded.bytes, ImageFormat::Png).unwrap();
    assert_eq!(decoded.to_rgba8(), first);

    let original = pattern(9, 7);
    let mut webp = Vec::new();
    original
        .write_with_encoder(image::codecs::webp::WebPEncoder::new_lossless(&mut webp))
        .unwrap();
    let encoded = codec::reencode(&webp, Mime::Webp).unwrap();
    assert_eq!(
        (encoded.mime, encoded.width, encoded.height),
        (Stored::Png, 9, 7)
    );
    let decoded = image::load_from_memory_with_format(&encoded.bytes, ImageFormat::Png).unwrap();
    assert_eq!(decoded.to_rgba8(), original.to_rgba8());
}

/* REQ-051: V-1: A thumbnail is a JPEG of at most 320 pixels per side and
48 KiB, keeping the aspect ratio; a small image keeps its size. */
#[test]
fn thumbnails_fit_320_pixels_and_48_kib() {
    let big = codec::reencode(&encode(&pattern(1200, 600), ImageFormat::Png), Mime::Png).unwrap();
    let thumb = codec::thumbnail(&big.bytes, big.mime).unwrap();
    assert_eq!(
        (thumb.mime, thumb.width, thumb.height),
        (Stored::Jpeg, 320, 160)
    );
    assert!(thumb.bytes.len() <= THUMB_BYTES);
    let small = codec::reencode(&encode(&pattern(40, 30), ImageFormat::Png), Mime::Png).unwrap();
    let thumb = codec::thumbnail(&small.bytes, small.mime).unwrap();
    assert_eq!((thumb.width, thumb.height), (40, 30));
    // When the lowest quality is still too large, the side is halved.
    let noise = RgbaImage::from_fn(320, 320, |x, y| {
        let v = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(97);
        image::Rgba(v.to_le_bytes())
    });
    let stored = codec::reencode(
        &encode(&DynamicImage::ImageRgba8(noise), ImageFormat::Png),
        Mime::Png,
    )
    .unwrap();
    let full = codec::thumbnail(&stored.bytes, stored.mime).unwrap();
    let cap = full.bytes.len() / 3;
    let halved = codec::thumbnail_within(&stored.bytes, stored.mime, cap).unwrap();
    assert!(halved.bytes.len() <= cap, "{} > {cap}", halved.bytes.len());
    assert!(
        halved.width < 320 && halved.width == halved.height,
        "{}",
        halved.width
    );
    assert!(codec::thumbnail_within(&stored.bytes, stored.mime, 10).is_err());
}

/* REQ-051: AC-3: The reference line names the stored file, its type, size
in pixels and bytes, for each stored type; it follows the user's text. */
#[test]
fn reference_lines_for_each_type() {
    let image = |mime, bytes| Attached {
        id: Uuid::nil(),
        path: PathBuf::from("/Users/u/.session-bridge/attachments/x.png"),
        mime,
        width: 1280,
        height: 720,
        bytes,
    };
    assert_eq!(
        reference_line(&image(Stored::Png, 340_212)),
        "Attached image: /Users/u/.session-bridge/attachments/x.png (png, 1280x720, 332 KiB)"
    );
    assert_eq!(
        reference_line(&image(Stored::Jpeg, 2_345_678)),
        "Attached image: /Users/u/.session-bridge/attachments/x.png (jpeg, 1280x720, 2.2 MiB)"
    );
    assert_eq!(size_label(1_023), "1023 B");
    assert_eq!(size_label(1_024), "1 KiB");
    assert_eq!(size_label(1_535), "1 KiB");
    assert_eq!(size_label(1_536), "2 KiB");
    assert_eq!(size_label(10 * 1024 * 1024), "10.0 MiB");
    let two = [image(Stored::Png, 1_000), image(Stored::Jpeg, 2_000)];
    let text = delivered_text("Look at these", &two);
    assert_eq!(
        text,
        format!(
            "Look at these\n\n{}\n{}",
            reference_line(&two[0]),
            reference_line(&two[1])
        )
    );
    assert_eq!(delivered_text("", &two[..1]), reference_line(&two[0]));
    assert_eq!(delivered_text("Only text", &[]), "Only text");
    for (mime, stored) in [
        (Mime::Png, Stored::Png),
        (Mime::Jpeg, Stored::Jpeg),
        (Mime::Gif, Stored::Png),
        (Mime::Webp, Stored::Png),
    ] {
        assert_eq!(mime.stored(), stored);
    }
}

/* REQ-051: The upload's name is for display only: never a path. */
#[test]
fn cleans_the_upload_name() {
    assert_eq!(clean_name("IMG_0042.HEIC.jpg"), "IMG_0042.HEIC.jpg");
    assert_eq!(clean_name("../../etc/passwd"), "etcpasswd");
    assert_eq!(clean_name("my photo (1).png"), "my_photo_1.png");
    assert_eq!(clean_name("..."), "image");
    assert_eq!(clean_name("<script>"), "script");
    assert_eq!(clean_name(&"a".repeat(200)).len(), 80);
}

/* REQ-051: AC-5: Chunks arrive in any order, a repeat with the same bytes
changes nothing, other bytes or a wrong size or index are refused, and a
finish before every chunk names the missing ones. */
#[test]
fn checks_chunks_and_completeness() {
    let size = CHUNK_MAX * 2 + 10;
    let up = upload(size);
    assert_eq!(up.total(), 3);
    assert_eq!(up.complete(), Err(AttachError::Missing("0, 1, 2".into())));
    assert_eq!(
        up.chunk(2, 10, [2; 32]),
        Ok(ChunkStep::Write {
            offset: CHUNK_MAX * 2
        })
    );
    let up = up.with_chunk(2, [2; 32]);
    assert_eq!(up.chunk(2, 10, [2; 32]), Ok(ChunkStep::Repeat));
    assert_eq!(up.chunk(2, 10, [9; 32]), Err(AttachError::ChunkChanged(2)));
    assert_eq!(
        up.chunk(3, 10, [0; 32]),
        Err(AttachError::ChunkIndex { index: 3, last: 2 })
    );
    assert_eq!(
        up.chunk(0, 10, [0; 32]),
        Err(AttachError::ChunkSize {
            index: 0,
            expected: CHUNK_MAX,
            got: 10
        })
    );
    assert_eq!(
        up.chunk(2, 11, [2; 32]),
        Err(AttachError::ChunkSize {
            index: 2,
            expected: 10,
            got: 11
        })
    );
    assert_eq!(up.complete(), Err(AttachError::Missing("0, 1".into())));
    let up = up.with_chunk(0, [0; 32]).with_chunk(1, [1; 32]);
    assert_eq!(up.complete(), Ok(()));
    assert!(!up.expired(100 + UPLOAD_SECONDS - 1));
    assert!(up.expired(100 + UPLOAD_SECONDS));
}

/* REQ-051: U-3: At most 4 unfinished uploads per client and 64 MiB staged;
expired uploads do not count. */
#[test]
fn limits_unfinished_uploads() {
    let phone = Client::Phone(Uuid::from_u128(7));
    let four: Vec<Upload> = (0..4).map(|_| upload(10)).collect();
    let refs: Vec<&Upload> = four.iter().collect();
    assert_eq!(
        check_begin(&refs, Client::Admin, 10, 200),
        Err(AttachError::TooManyUploads)
    );
    assert_eq!(check_begin(&refs, phone, 10, 200), Ok(()));
    assert_eq!(
        check_begin(&refs, Client::Admin, 10, 100 + UPLOAD_SECONDS),
        Ok(())
    );
    let big: Vec<Upload> = (0..3).map(|_| upload(MAX_STAGED / 3)).collect();
    let refs: Vec<&Upload> = big.iter().collect();
    assert_eq!(
        check_begin(&refs, phone, MAX_STAGED / 3 + 10, 200),
        Err(AttachError::Staging)
    );
}

/* REQ-051: AC-7: A message takes at most 4 images, each once, each finished
by the same client and never sent before. */
#[test]
fn checks_the_images_of_a_send() {
    let phone = Client::Phone(Uuid::from_u128(7));
    let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
    let mut records: BTreeMap<Uuid, Record> =
        ids.iter().map(|id| (*id, record(Client::Admin))).collect();
    assert_eq!(check_send(&records, &ids[..4], Client::Admin), Ok(()));
    assert_eq!(
        check_send(&records, &ids, Client::Admin),
        Err(AttachError::TooManyImages)
    );
    assert_eq!(
        check_send(&records, &[ids[0], ids[0]], Client::Admin),
        Err(AttachError::Repeated)
    );
    assert_eq!(
        check_send(&records, &ids[..1], phone),
        Err(AttachError::UnknownImage)
    );
    assert_eq!(
        check_send(&records, &[Uuid::from_u128(99)], Client::Admin),
        Err(AttachError::UnknownImage)
    );
    records.get_mut(&ids[0]).unwrap().sent_at = Some(5);
    assert_eq!(
        check_send(&records, &ids[..1], Client::Admin),
        Err(AttachError::Used)
    );
    records.get_mut(&ids[1]).unwrap().removed = Some(Removed::Deleted);
    assert_eq!(
        check_send(&records, &ids[1..2], Client::Admin),
        Err(AttachError::UnknownImage)
    );
}

/* REQ-051: AC-9, R-1, S-4: Retention removes an image 30 days after its
message, or once every message carrying it is deleted; an image never sent
is forgotten after an hour. */
#[test]
fn sweeps_by_age_and_deletion() {
    let m1 = Uuid::from_u128(1);
    let m2 = Uuid::from_u128(2);
    let unsent = record(Client::Admin);
    assert_eq!(sweep(&unsent, 1_000 + UNSENT_SECONDS - 1), Sweep::Keep);
    assert_eq!(sweep(&unsent, 1_000 + UNSENT_SECONDS), Sweep::Forget);
    let sent = Record {
        sent_at: Some(2_000),
        message_ids: vec![m1, m2],
        ..record(Client::Admin)
    };
    assert_eq!(sweep(&sent, 2_000 + KEEP_SECONDS - 1), Sweep::Keep);
    assert_eq!(
        sweep(&sent, 2_000 + KEEP_SECONDS),
        Sweep::Remove(Removed::Expired)
    );
    let one_deleted = Record {
        deleted_ids: vec![m1],
        ..sent.clone()
    };
    assert_eq!(sweep(&one_deleted, 3_000), Sweep::Keep);
    let all_deleted = Record {
        deleted_ids: vec![m2, m1],
        ..sent.clone()
    };
    assert_eq!(sweep(&all_deleted, 3_000), Sweep::Remove(Removed::Deleted));
    let removed = Record {
        removed: Some(Removed::Expired),
        ..sent
    };
    assert_eq!(sweep(&removed, u64::MAX), Sweep::Keep);
    assert_eq!(Removed::Expired.text(), "Image removed after 30 days");
}
