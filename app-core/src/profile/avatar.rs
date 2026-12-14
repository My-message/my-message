//! Avatar images.
//!
//! * [`normalize_avatar`]: the user's own photo (PNG, JPEG or still WebP)
//!   becomes a centre-cropped, at most 256×256 lossy WebP of at most 64 KB.
//!   The output is freshly encoded pixels only, so EXIF, GPS and any other
//!   metadata of the source cannot survive.
//! * [`verify_received_avatar`]: a peer's avatar is checked (size, hash,
//!   format, dimensions, no animation) before any pixel is decoded, then
//!   re-encoded the same way, so the UI only ever gets our own output.

use image::codecs::webp::WebPDecoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops::FilterType};
use std::io::Cursor;

/// Side of a normalized avatar, in pixels.
pub const AVATAR_SIZE: u32 = 256;
/// Largest avatar file we produce or accept.
pub const MAX_AVATAR_BYTES: usize = 64 * 1024;
/// Largest avatar dimensions accepted from a peer.
pub const MAX_RECEIVED_SIDE: u32 = 512;
/// Largest source photo the user can pick.
pub const MAX_SOURCE_BYTES: usize = 40 * 1024 * 1024;
/// Largest source photo dimensions (a 16k photo is already unusual).
pub const MAX_SOURCE_SIDE: u32 = 16_384;
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;
const QUALITIES: [f32; 7] = [80.0, 70.0, 60.0, 50.0, 40.0, 30.0, 20.0];

/// BLAKE3 of an avatar file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AvatarHash(pub [u8; 32]);

impl AvatarHash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The 16 hex characters announced in mDNS (`av`).
    pub fn short(&self) -> String {
        self.to_hex()[..16].to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Avatar {
    pub webp: Vec<u8>,
    pub hash: AvatarHash,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AvatarError {
    #[error("image file is too large")]
    TooLarge,
    #[error("image dimensions are too large")]
    TooManyPixels,
    #[error("unsupported image format")]
    Unsupported,
    #[error("animated images are not allowed")]
    Animated,
    #[error("avatar does not match its announced hash")]
    HashMismatch,
    #[error("image could not be decoded: {0}")]
    Decode(String),
    #[error("could not encode the avatar small enough")]
    Encode,
}

fn decode_err(e: impl std::fmt::Display) -> AvatarError {
    AvatarError::Decode(e.to_string())
}

/// Prepare the user's own photo.
pub fn normalize_avatar(input: &[u8]) -> Result<Avatar, AvatarError> {
    if input.len() > MAX_SOURCE_BYTES {
        return Err(AvatarError::TooLarge);
    }
    let mut reader = ImageReader::new(Cursor::new(input))
        .with_guessed_format()
        .map_err(decode_err)?;
    let format = reader.format().ok_or(AvatarError::Unsupported)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(AvatarError::Unsupported);
    }
    if format == ImageFormat::WebP && is_animated_webp(input)? {
        return Err(AvatarError::Animated);
    }
    reader.limits(limits(MAX_SOURCE_SIDE));
    let mut decoder = reader.into_decoder().map_err(decode_err)?;
    let (w, h) = decoder.dimensions();
    if w > MAX_SOURCE_SIDE || h > MAX_SOURCE_SIDE {
        return Err(AvatarError::TooManyPixels);
    }
    // Phone photos are often stored sideways with an orientation tag.
    let orientation = decoder.orientation().map_err(decode_err)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(decode_err)?;
    img.apply_orientation(orientation);
    encode(square(img))
}

/// Check a peer's avatar against the hash from its signed profile, then
/// re-encode it. Nothing is decoded until size, hash, format, animation and
/// dimensions have all passed.
pub fn verify_received_avatar(bytes: &[u8], expected: &AvatarHash) -> Result<Avatar, AvatarError> {
    if bytes.len() > MAX_AVATAR_BYTES {
        return Err(AvatarError::TooLarge);
    }
    if AvatarHash::of(bytes) != *expected {
        return Err(AvatarError::HashMismatch);
    }
    if image::guess_format(bytes).ok() != Some(ImageFormat::WebP) {
        return Err(AvatarError::Unsupported);
    }
    // Our own reading of the header: dimensions and the animation flag are
    // checked before any decoder code sees the file.
    let header = webp_header(bytes).ok_or(AvatarError::Unsupported)?;
    if header.animated {
        return Err(AvatarError::Animated);
    }
    if header.width > MAX_RECEIVED_SIDE || header.height > MAX_RECEIVED_SIDE {
        return Err(AvatarError::TooManyPixels);
    }
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(decode_err)?;
    let (w, h) = decoder.dimensions();
    if decoder.has_animation() || w > MAX_RECEIVED_SIDE || h > MAX_RECEIVED_SIDE {
        return Err(AvatarError::TooManyPixels);
    }
    decoder
        .set_limits(limits(MAX_RECEIVED_SIDE))
        .map_err(decode_err)?;
    let img = DynamicImage::from_decoder(decoder).map_err(decode_err)?;
    encode(square(img))
}

struct WebpHeader {
    width: u32,
    height: u32,
    animated: bool,
}

/// Dimensions and animation flag from the first chunk of a WebP file
/// (`VP8X`, `VP8 ` or `VP8L`), without decoding anything.
fn webp_header(b: &[u8]) -> Option<WebpHeader> {
    if b.len() < 30 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    let u24 = |i: usize| u32::from(b[i]) | u32::from(b[i + 1]) << 8 | u32::from(b[i + 2]) << 16;
    let u16le = |i: usize| u32::from(b[i]) | u32::from(b[i + 1]) << 8;
    match &b[12..16] {
        b"VP8X" => Some(WebpHeader {
            width: u24(24) + 1,
            height: u24(27) + 1,
            animated: b[20] & 0x02 != 0,
        }),
        b"VP8 " if b[23..26] == [0x9d, 0x01, 0x2a] => Some(WebpHeader {
            width: u16le(26) & 0x3fff,
            height: u16le(28) & 0x3fff,
            animated: false,
        }),
        b"VP8L" if b[20] == 0x2f => {
            let bits = u32::from_le_bytes(b[21..25].try_into().ok()?);
            Some(WebpHeader {
                width: (bits & 0x3fff) + 1,
                height: ((bits >> 14) & 0x3fff) + 1,
                animated: false,
            })
        }
        _ => None,
    }
}

fn limits(side: u32) -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(side);
    l.max_image_height = Some(side);
    l.max_alloc = Some(MAX_DECODE_ALLOC);
    l
}

fn is_animated_webp(bytes: &[u8]) -> Result<bool, AvatarError> {
    Ok(WebPDecoder::new(Cursor::new(bytes))
        .map_err(decode_err)?
        .has_animation())
}

/// Centre square, scaled down to at most [`AVATAR_SIZE`].
fn square(img: DynamicImage) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    let side = w.min(h);
    let cropped = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    if side > AVATAR_SIZE {
        cropped.resize_exact(AVATAR_SIZE, AVATAR_SIZE, FilterType::Lanczos3)
    } else {
        cropped
    }
}

/// Lossy WebP, lowering quality until it fits in [`MAX_AVATAR_BYTES`].
fn encode(img: DynamicImage) -> Result<Avatar, AvatarError> {
    let (w, h) = (img.width(), img.height());
    let alpha = img.color().has_alpha();
    let pixels = if alpha {
        img.into_rgba8().into_raw()
    } else {
        img.into_rgb8().into_raw()
    };
    let encoder = if alpha {
        webp::Encoder::from_rgba(&pixels, w, h)
    } else {
        webp::Encoder::from_rgb(&pixels, w, h)
    };
    for q in QUALITIES {
        let out = encoder.encode(q);
        if out.len() <= MAX_AVATAR_BYTES {
            let webp = out.to_vec();
            return Ok(Avatar {
                hash: AvatarHash::of(&webp),
                webp,
            });
        }
    }
    Err(AvatarError::Encode)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};

    const GPS_MARKER: &[u8] = b"GPS 13.7563N 100.5018E secret-location";

    /// A JPEG with an EXIF block holding a GPS IFD and a marker string.
    pub(crate) fn jpeg_with_gps(w: u32, h: u32) -> Vec<u8> {
        let img = RgbImage::from_fn(w, h, |x, y| {
            Rgb([
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x ^ y) & 0xff) as u8,
            ])
        });
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
            .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
            .unwrap();

        // TIFF: IFD0 { ImageDescription -> marker, GPSInfo -> GPS IFD },
        // GPS IFD { GPSLatitudeRef = "N" }.
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        let gps_ifd = 8 + 2 + 2 * 12 + 4;
        let text_at = gps_ifd + 2 + 12 + 4;
        let entry = |t: &mut Vec<u8>, tag: u16, ty: u16, n: u32, v: u32| {
            t.extend_from_slice(&tag.to_le_bytes());
            t.extend_from_slice(&ty.to_le_bytes());
            t.extend_from_slice(&n.to_le_bytes());
            t.extend_from_slice(&v.to_le_bytes());
        };
        tiff.extend_from_slice(&2u16.to_le_bytes());
        entry(
            &mut tiff,
            0x010e,
            2,
            GPS_MARKER.len() as u32 + 1,
            text_at as u32,
        );
        entry(&mut tiff, 0x8825, 4, 1, gps_ifd as u32);
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        entry(&mut tiff, 0x0001, 2, 2, u32::from_le_bytes(*b"N\0\0\0"));
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(GPS_MARKER);
        tiff.push(0);

        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = jpeg[..2].to_vec(); // SOI
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn contains(h: &[u8], n: &[u8]) -> bool {
        h.windows(n.len()).any(|w| w == n)
    }

    /// RIFF chunk ids of a WebP file.
    fn webp_chunks(b: &[u8]) -> Vec<String> {
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(&b[8..12], b"WEBP");
        let mut out = Vec::new();
        let mut at = 12;
        while at + 8 <= b.len() {
            out.push(String::from_utf8_lossy(&b[at..at + 4]).into_owned());
            let len = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
            at += 8 + len + (len & 1);
        }
        out
    }

    #[test]
    fn large_photo_with_gps_becomes_a_small_clean_webp() {
        let src = jpeg_with_gps(4000, 3000);
        assert!(contains(&src, GPS_MARKER), "test photo carries the marker");
        assert!(contains(&src, b"Exif\0\0"));

        let a = normalize_avatar(&src).unwrap();
        assert!(a.webp.len() <= MAX_AVATAR_BYTES, "{} bytes", a.webp.len());
        let (w, h) = image::load_from_memory(&a.webp)
            .unwrap()
            .into_rgb8()
            .dimensions();
        assert_eq!((w, h), (AVATAR_SIZE, AVATAR_SIZE));
        assert!(!contains(&a.webp, GPS_MARKER));
        assert!(!contains(&a.webp, b"Exif"));
        for chunk in webp_chunks(&a.webp) {
            assert!(
                ["VP8 ", "VP8L", "VP8X", "ALPH"].contains(&chunk.as_str()),
                "unexpected chunk {chunk}"
            );
        }
        assert_eq!(a.hash, AvatarHash::of(&a.webp));
    }

    #[test]
    fn small_and_transparent_images_keep_their_size_and_alpha() {
        let img = RgbaImage::from_fn(100, 60, |x, _| Rgba([200, 10, 10, (x * 2) as u8]));
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(img.as_raw(), 100, 60, image::ExtendedColorType::Rgba8)
            .unwrap();
        let a = normalize_avatar(&png).unwrap();
        let out = image::load_from_memory(&a.webp).unwrap();
        assert_eq!((out.width(), out.height()), (60, 60));
        assert!(out.color().has_alpha());
    }

    #[test]
    fn unsupported_formats_are_refused() {
        assert_eq!(
            normalize_avatar(b"GIF89a....").unwrap_err(),
            AvatarError::Unsupported
        );
        assert_eq!(
            normalize_avatar(b"just some text").unwrap_err(),
            AvatarError::Unsupported
        );
    }

    fn own_avatar() -> Avatar {
        normalize_avatar(&jpeg_with_gps(300, 300)).unwrap()
    }

    #[test]
    fn a_received_avatar_with_the_right_hash_is_accepted_and_re_encoded() {
        let a = own_avatar();
        let got = verify_received_avatar(&a.webp, &a.hash).unwrap();
        assert!(got.webp.len() <= MAX_AVATAR_BYTES);
        assert!(image::load_from_memory(&got.webp).is_ok());
    }

    #[test]
    fn hash_mismatch_is_refused() {
        let a = own_avatar();
        let mut wrong = a.hash;
        wrong.0[0] ^= 1;
        assert_eq!(
            verify_received_avatar(&a.webp, &wrong).unwrap_err(),
            AvatarError::HashMismatch
        );
    }

    #[test]
    fn oversized_files_are_refused_before_hashing() {
        let big = vec![0u8; MAX_AVATAR_BYTES + 1];
        assert_eq!(
            verify_received_avatar(&big, &AvatarHash::of(&big)).unwrap_err(),
            AvatarError::TooLarge
        );
    }

    /// A WebP whose header claims a `w`×`h` canvas, with no pixel data.
    fn fake_webp(w: u32, h: u32, animated: bool) -> Vec<u8> {
        let mut vp8x = vec![if animated { 0x02 } else { 0x00 }, 0, 0, 0];
        vp8x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        vp8x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        let mut body = b"WEBPVP8X".to_vec();
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&vp8x);
        if animated {
            body.extend_from_slice(b"ANIM");
            body.extend_from_slice(&6u32.to_le_bytes());
            body.extend_from_slice(&[0; 6]);
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn a_20000_pixel_avatar_is_refused_without_decoding() {
        let fake = fake_webp(20_000, 20_000, false);
        assert_eq!(
            verify_received_avatar(&fake, &AvatarHash::of(&fake)).unwrap_err(),
            AvatarError::TooManyPixels
        );
    }

    #[test]
    fn animated_and_non_webp_avatars_from_peers_are_refused() {
        let anim = fake_webp(64, 64, true);
        assert_eq!(
            verify_received_avatar(&anim, &AvatarHash::of(&anim)).unwrap_err(),
            AvatarError::Animated
        );
        let jpeg = jpeg_with_gps(32, 32);
        assert_eq!(
            verify_received_avatar(&jpeg, &AvatarHash::of(&jpeg)).unwrap_err(),
            AvatarError::Unsupported
        );
    }

    #[test]
    fn header_reader_agrees_with_real_encoder_output() {
        let a = own_avatar();
        let h = super::webp_header(&a.webp).unwrap();
        assert_eq!((h.width, h.height, h.animated), (256, 256, false));
    }

    #[test]
    fn short_hash_is_16_hex_chars() {
        let h = AvatarHash([0xab; 32]);
        assert_eq!(h.short(), "abababababababab");
        assert_eq!(h.to_hex().len(), 64);
    }
}
