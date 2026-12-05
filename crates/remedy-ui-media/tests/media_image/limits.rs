//! Size limits on untrusted images: a header or a compressed SVG must not be able to ask for
//! gigabytes. Its own test binary, since the pixel limit is set for the whole process.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, reason = "tests")]

use std::io::Write;

use remedy_ui_media::media_image::{
    DEFAULT_MAX_PIXELS, DecodeError, decode, max_pixels, set_max_pixels, svg,
};

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&vec![0u8; (w * h * 4) as usize]).unwrap();
    drop(writer);
    out
}

#[test]
fn limits_hold_for_images_and_svgs() {
    assert_eq!(max_pixels(), DEFAULT_MAX_PIXELS);
    let small = png(64, 64);
    assert!(decode(&small, None).is_ok());

    // An image over the limit is refused before its pixels are allocated.
    set_max_pixels(64 * 63);
    assert!(matches!(decode(&small, None), Err(DecodeError::TooLarge { width: 64, height: 64 })));

    // So is an SVG whose natural size is over it.
    let big_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40000" height="40000"/>"#;
    set_max_pixels(DEFAULT_MAX_PIXELS);
    assert!(matches!(svg::render(big_svg, None, None), Err(DecodeError::TooLarge { .. })));
    assert!(svg::render(big_svg, Some((32, 32)), None).is_ok());

    // A compressed SVG that inflates past the limit is refused instead of inflated whole.
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    gz.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><!--"#).unwrap();
    gz.write_all(&vec![b' '; 40 << 20]).unwrap();
    gz.write_all(b"--></svg>").unwrap();
    let bomb = gz.finish().unwrap();
    assert!(bomb.len() < 1 << 20);
    assert!(matches!(svg::size(&bomb), Err(DecodeError::Malformed(_))));

    // A small one still reads.
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="12"/>"#).unwrap();
    assert_eq!(svg::size(&gz.finish().unwrap()).unwrap(), (10, 12));
}
