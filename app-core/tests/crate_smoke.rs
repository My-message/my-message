//! Smoke tests for the crates chosen in task 1.2: each one links and does
//! the one thing we picked it for. Real feature tests live with the features.

#[test]
fn sqlcipher_encrypts_the_file() {
    let dir = std::env::temp_dir().join(format!("mymsg-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("smoke.db");
    let _ = std::fs::remove_file(&path);

    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.pragma_update(None, "key", "smoke-test-key").unwrap();
    let cipher: String = conn
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .unwrap();
    assert!(!cipher.is_empty(), "SQLCipher is not linked");
    conn.execute_batch("CREATE TABLE t(x TEXT); INSERT INTO t VALUES ('secret-marker');")
        .unwrap();
    drop(conn);

    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.starts_with(b"SQLite format 3"), "header is plaintext");
    assert!(
        !raw.windows(13).any(|w| w == b"secret-marker"),
        "row data is plaintext"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn blake3_matches_known_vector() {
    // BLAKE3 of the empty input, from the official test vectors.
    assert_eq!(
        blake3::hash(b"").to_hex().as_str(),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
}

#[test]
fn snow_supports_our_noise_pattern() {
    let params: snow::params::NoiseParams = "Noise_XX_25519_ChaChaPoly_BLAKE2s".parse().unwrap();
    let builder = snow::Builder::new(params);
    let kp = builder.generate_keypair().unwrap();
    assert_eq!(kp.public.len(), 32);
}

#[test]
fn webp_round_trip_stays_small() {
    let img = image::RgbaImage::from_fn(256, 256, |x, y| {
        image::Rgba([x as u8, y as u8, (x ^ y) as u8, 255])
    });
    let encoded = webp::Encoder::from_rgba(&img, 256, 256).encode(80.0);
    assert!(encoded.len() <= 64 * 1024, "avatar over 64 KB");
    let decoded = image::load_from_memory_with_format(&encoded, image::ImageFormat::WebP).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (256, 256));
}
