//! Images pasted into a chat: checked, rewritten as PNG and kept in the
//! app's data folder until history retention removes them.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Largest pasted image accepted, before and after decoding.
pub const MAX_BYTES: usize = 20 * 1024 * 1024;

/// Where pasted images live, under the app's data folder.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("pasted")
}

/// Decode what the page sent (base64 of any image the clipboard held) and
/// encode it again as PNG. Rewriting drops whatever metadata came along and
/// means the recipient always gets a PNG.
pub fn to_png(b64: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    if b64.len() > MAX_BYTES / 3 * 4 + 4 {
        return Err("ภาพใหญ่เกิน 20 MB".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|_| "ข้อมูลภาพเสีย".to_string())?;
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "ไม่ใช่ไฟล์ภาพ".to_string())?;
    reader.limits(limits());
    let img = reader
        .decode()
        .map_err(|_| "ไม่ใช่ไฟล์ภาพที่รองรับ".to_string())?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| format!("บันทึกภาพไม่ได้: {e}"))?;
    if out.len() > MAX_BYTES {
        return Err("ภาพใหญ่เกิน 20 MB".into());
    }
    Ok(out)
}

/// Memory limits for decoding images that came from outside the app.
pub fn limits() -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(16_384);
    l.max_image_height = Some(16_384);
    l.max_alloc = Some(512 * 1024 * 1024);
    l
}

/// The page sends its local time as `YYYY-MM-DD HH.MM.SS`: the name the
/// recipient sees should be in the sender's own time. Anything else is
/// refused, so nothing from the page reaches a path.
pub fn valid_stamp(stamp: &str) -> bool {
    let b = stamp.as_bytes();
    b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b'.',
            _ => c.is_ascii_digit(),
        })
}

/// `ภาพหน้าจอ <stamp>.png` in `dir`, with ` (2)`, ` (3)`… when taken.
pub fn free_path(dir: &Path, stamp: &str) -> PathBuf {
    let base = format!("ภาพหน้าจอ {stamp}");
    let mut p = dir.join(format!("{base}.png"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} ({n}).png"));
        n += 1;
    }
    p
}

/// Delete pasted images last changed before `cutoff` (ms since epoch),
/// except those still waiting to be sent. Returns how many went.
pub fn purge(dir: &Path, cutoff_ms: i64, keep: &HashSet<PathBuf>) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let cutoff = SystemTime::UNIX_EPOCH + Duration::from_millis(cutoff_ms.max(0) as u64);
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < cutoff);
        if old && p.is_file() && !keep.contains(&p) && std::fs::remove_file(&p).is_ok() {
            n += 1;
        }
    }
    n
}

/// Long side at most this many pixels in a chat thumbnail.
pub const THUMB: u32 = 320;

/// A small WebP of the image at `path`, or `None` if it is gone or is not
/// an image this app reads.
pub fn thumbnail(path: &Path) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    reader.limits(limits());
    let img = reader.decode().ok()?;
    let small = img.thumbnail(THUMB, THUMB).to_rgba8();
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(small)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::WebP)
        .ok()?;
    Some(out)
}

/// Whether a file name looks like an image the chat shows as a thumbnail.
pub fn looks_like_image(name: &str) -> bool {
    let lower = name.to_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mm-pasted-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn jpeg_b64() -> String {
        let img = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 30, 30]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    #[test]
    fn any_image_becomes_a_png_that_opens() {
        let png = to_png(&jpeg_b64()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (40, 20));
    }

    #[test]
    fn what_is_not_an_image_is_refused() {
        let text = base64::engine::general_purpose::STANDARD.encode("hello, not a picture");
        assert!(to_png(&text).is_err());
        assert!(to_png("@@not base64@@").is_err());
        let huge = "A".repeat(MAX_BYTES / 3 * 4 + 100);
        assert_eq!(to_png(&huge).unwrap_err(), "ภาพใหญ่เกิน 20 MB");
    }

    #[test]
    fn only_a_plain_stamp_is_accepted() {
        assert!(valid_stamp("2026-12-15 14.05.33"));
        for bad in [
            "2026-12-15 14:05:33",
            "../../x",
            "2026-12-15 14.05.3",
            "2026-12-15 14.05.33x",
            "abcd-ef-gh ij.kl.mn",
        ] {
            assert!(!valid_stamp(bad), "{bad}");
        }
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let d = tmp("names");
        let a = free_path(&d, "2026-12-15 14.05.33");
        assert_eq!(a.file_name().unwrap(), "ภาพหน้าจอ 2026-12-15 14.05.33.png");
        std::fs::write(&a, b"x").unwrap();
        let b = free_path(&d, "2026-12-15 14.05.33");
        assert_eq!(
            b.file_name().unwrap(),
            "ภาพหน้าจอ 2026-12-15 14.05.33 (2).png"
        );
        std::fs::write(&b, b"x").unwrap();
        let c = free_path(&d, "2026-12-15 14.05.33");
        assert_eq!(
            c.file_name().unwrap(),
            "ภาพหน้าจอ 2026-12-15 14.05.33 (3).png"
        );
    }

    #[test]
    fn purge_removes_old_files_but_keeps_waiting_and_new_ones() {
        let d = tmp("purge");
        let old = d.join("old.png");
        let waiting = d.join("waiting.png");
        let new = d.join("new.png");
        for p in [&old, &waiting, &new] {
            std::fs::write(p, b"x").unwrap();
        }
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        // Everything written above is "older" than a cutoff a minute ahead…
        let keep: HashSet<PathBuf> = [waiting.clone()].into();
        assert_eq!(purge(&d, now + 60_000, &keep), 2);
        assert!(!old.exists() && !new.exists());
        assert!(waiting.exists(), "still waiting to be sent");
        // …and nothing is older than a cutoff an hour back.
        std::fs::write(&new, b"x").unwrap();
        assert_eq!(purge(&d, now - 3_600_000, &HashSet::new()), 0);
        assert!(new.exists());
        assert_eq!(purge(&d.join("missing"), now, &HashSet::new()), 0);
    }

    #[test]
    fn thumbnails_are_small_and_missing_files_give_none() {
        let d = tmp("thumb");
        let p = d.join("big.png");
        image::RgbImage::from_pixel(1000, 500, image::Rgb([1, 2, 3]))
            .save(&p)
            .unwrap();
        let t = image::load_from_memory(&thumbnail(&p).unwrap()).unwrap();
        assert_eq!((t.width(), t.height()), (THUMB, THUMB / 2));
        assert!(thumbnail(&d.join("gone.png")).is_none());
        std::fs::write(d.join("fake.png"), b"not an image").unwrap();
        assert!(thumbnail(&d.join("fake.png")).is_none());
    }

    #[test]
    fn image_names() {
        assert!(looks_like_image("ภาพหน้าจอ.PNG"));
        assert!(looks_like_image("a.jpeg"));
        assert!(!looks_like_image("report.pdf"));
    }
}
