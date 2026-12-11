//! Images kept with memories (5.1).
//!
//! An image arrives as bytes: from a file, a pipe, the clipboard. It is read once,
//! downscaled, and stored as WebP in the folder's own file; the original is never
//! changed, moved or removed, and no loose file is written. (Jack, 9 Nov 2026: "no
//! files. all in the database"; "the images are for agents. humans are incidental".)
//!
//! The settings were chosen by eye and by reading on 10 Nov 2026, on real
//! screenshots: at 1568 px and quality 80 a person can't tell WebP from PNG, and an
//! agent still reads every line a full step smaller. 1568 px is also the most that
//! Claude models before 4.7 look at, so no model throws away what is stored.

use sha2::{Digest, Sha256};

/// The longest side an image is stored at. A smaller image is never scaled up.
pub const LONG_EDGE: u32 = 1568;
/// WebP quality.
pub const QUALITY: f32 = 80.0;
/// What every stored image is.
pub const MEDIA_TYPE: &str = "image/webp";
/// The largest file that will be read. A full-screen capture is 1 to 6 MB.
pub const MAX_INPUT_BYTES: usize = 40 * 1024 * 1024;
/// How many images one memory can carry. Five, as Claude Desktop allows in a
/// message (Jack, 10 Nov 2026): "adding replies with addl images forces the human
/// to think twice." Each one costs a reader about 1,750 tokens to look at.
pub const MAX_PER_MEMORY: usize = 5;

/// An image ready to store.
#[derive(Debug, Clone)]
pub struct Picture {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Of `data`, lowercase hex.
    pub sha256: String,
}

/// Read an image's bytes, but never more than `MAX_INPUT_BYTES`: a file or a pipe
/// far larger than any image is refused while it is being read, not after all of
/// it has been taken into memory.
pub fn read_capped(from: impl std::io::Read) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    from.take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("couldn't read it: {}", e))?;
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(format!("That is over {} MB, more than Geniuz reads for one image.", MAX_INPUT_BYTES / (1024 * 1024)));
    }
    Ok(bytes)
}

/// What a Claude model spends to look at an image: one token per 28 x 28 px patch.
pub fn tokens(width: u32, height: u32) -> u32 {
    width.div_ceil(28) * height.div_ceil(28)
}

/// An image as the text a web page or a model takes: `data:image/webp;base64,…`.
pub fn data_url(media_type: &str, data: &[u8]) -> String {
    use base64::Engine;
    format!("data:{};base64,{}", media_type, base64::engine::general_purpose::STANDARD.encode(data))
}

/// The bytes inside a `data:…;base64,…` address, as a web page hands over a pasted
/// or dropped image.
pub fn from_data_url(url: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    // Base64 is a third longer than the bytes it carries: refuse before decoding.
    if url.len() > MAX_INPUT_BYTES / 3 * 4 + 1024 {
        return Err(format!("That is over {} MB, more than Geniuz reads for one image.", MAX_INPUT_BYTES / (1024 * 1024)));
    }
    let (head, body) = url.split_once(',').ok_or("That isn't an image Geniuz can read.")?;
    if !head.starts_with("data:") || !head.ends_with(";base64") {
        return Err("That isn't an image Geniuz can read.".to_string());
    }
    base64::engine::general_purpose::STANDARD
        .decode(body.trim())
        .map_err(|_| "That isn't an image Geniuz can read.".to_string())
}

/// Lowercase hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{:02x}", b)).collect()
}

/// Turn an image's bytes into what is stored: turned upright, at most `LONG_EDGE`
/// on its longest side, as WebP. An animation keeps its first frame.
pub fn prepare(bytes: &[u8]) -> Result<Picture, String> {
    use image::{DynamicImage, ImageDecoder, ImageReader};

    if bytes.is_empty() {
        return Err("That image is empty.".to_string());
    }
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "That image is {} MB; the most Geniuz reads is {} MB.",
            bytes.len() / (1024 * 1024),
            MAX_INPUT_BYTES / (1024 * 1024)
        ));
    }
    const NOT_AN_IMAGE: &str = "That isn't an image Geniuz can read. It reads PNG, JPEG, WebP, GIF, BMP and TIFF.";
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| NOT_AN_IMAGE.to_string())?;
    // A small file can claim an enormous canvas. Refuse before allocating it. 384 MB
    // is three times what the largest image seen in testing needed (4097 x 7237).
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(384 * 1024 * 1024);
    // The JPEG decoder paints what is missing from a file cut short grey, and calls the
    // picture whole.
    if reader.format() == Some(image::ImageFormat::Jpeg) && jpeg_is_cut_off(bytes) {
        return Err("That JPEG is cut off: the file ends before its picture does, as when a download or a copy didn't finish.".to_string());
    }
    reader.limits(limits);
    // The size is checked as the decoder is made (for some formats as the file's
    // header is read), and again as the pixels are.
    let unreadable = |e: image::ImageError| match e {
        image::ImageError::Limits(_) => "That image is too large to read: more than 16,384 pixels on a side, or more pixels than Geniuz will hold at once.".to_string(),
        _ => NOT_AN_IMAGE.to_string(),
    };
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    // A phone photo is stored sideways with a note saying which way is up. WebP
    // output drops the note, so turn the pixels now.
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut im = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    im.apply_orientation(orientation);

    let (w, h) = (im.width(), im.height());
    if w == 0 || h == 0 {
        return Err(NOT_AN_IMAGE.to_string());
    }
    let scale = (LONG_EDGE as f64 / w.max(h) as f64).min(1.0);
    if scale < 1.0 {
        let nw = ((w as f64 * scale).round() as u32).max(1);
        let nh = ((h as f64 * scale).round() as u32).max(1);
        im = im.resize_exact(nw, nh, image::imageops::FilterType::Lanczos3);
    }
    let (width, height) = (im.width(), im.height());

    // Alpha only when the image's format has it: one without is smaller. (A format
    // with alpha whose pixels all happen to be opaque keeps its alpha channel.)
    let encoded = if im.color().has_alpha() {
        let px = im.to_rgba8();
        webp::Encoder::from_rgba(&px, width, height).encode_simple(false, QUALITY).map(|m| m.to_vec())
    } else {
        let px = im.to_rgb8();
        webp::Encoder::from_rgb(&px, width, height).encode_simple(false, QUALITY).map(|m| m.to_vec())
    };
    let data = encoded.map_err(|e| format!("Couldn't store that image as WebP: {:?}", e))?;
    if data.is_empty() {
        return Err("Couldn't store that image as WebP.".to_string());
    }
    let sha256 = sha256_hex(&data);
    Ok(Picture { data, width, height, sha256 })
}

/// Whether a JPEG's bytes run out before its end marker. Its parts are followed by
/// their lengths, and each scan's coded data to the marker after it, so a thumbnail's
/// own end marker inside the EXIF part is passed over, and whatever follows the end
/// (a phone's motion photo puts a video there) is not looked at. What this can't make
/// out is left to the decoder.
fn jpeg_is_cut_off(bytes: &[u8]) -> bool {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return false;
    }
    let mut i = 2;
    loop {
        // A marker: 0xFF, perhaps more 0xFF as fill, then its code.
        if i >= bytes.len() {
            return true;
        }
        if bytes[i] != 0xFF {
            return false;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        let Some(&code) = bytes.get(i) else { return true };
        i += 1;
        match code {
            0xD9 => return false,
            // Markers with nothing after them.
            0x01 | 0xD0..=0xD7 => continue,
            _ => {}
        }
        let Some(len) = bytes.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize) else { return true };
        if len < 2 {
            return false;
        }
        i += len;
        if code == 0xDA {
            // A scan's coded data, to the next marker. In it a 0xFF is followed by 0x00
            // or a restart marker.
            loop {
                if i >= bytes.len() {
                    return true;
                }
                if bytes[i] == 0xFF {
                    match bytes.get(i + 1) {
                        None => return true,
                        Some(0x00) | Some(0xD0..=0xD7) => i += 2,
                        Some(0xFF) => i += 1,
                        Some(_) => break,
                    }
                } else {
                    i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let im = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, 120]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(im)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_large_image_is_stored_at_1568_on_its_long_side_as_webp() {
        let p = prepare(&png(3136, 1960)).unwrap();
        assert_eq!((p.width, p.height), (1568, 980));
        assert_eq!(&p.data[0..4], b"RIFF");
        assert_eq!(&p.data[8..12], b"WEBP");
        assert_eq!(p.sha256.len(), 64);
        // A tall one is held to the same long side.
        let tall = prepare(&png(1000, 4000)).unwrap();
        assert_eq!((tall.width, tall.height), (392, 1568));
    }

    #[test]
    fn a_small_image_is_never_scaled_up() {
        let p = prepare(&png(202, 180)).unwrap();
        assert_eq!((p.width, p.height), (202, 180));
    }

    #[test]
    fn the_same_bytes_always_store_the_same_bytes() {
        let src = png(800, 600);
        assert_eq!(prepare(&src).unwrap().sha256, prepare(&src).unwrap().sha256);
    }

    #[test]
    fn what_is_not_an_image_is_refused_in_plain_words() {
        assert!(prepare(b"").unwrap_err().contains("empty"));
        let e = prepare(b"just some words, not a picture").unwrap_err();
        assert!(e.contains("isn't an image"), "{e}");
        // A truncated PNG is refused, not stored broken.
        let mut cut = png(400, 300);
        cut.truncate(60);
        assert!(prepare(&cut).is_err());
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let im = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, 20]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(im)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .unwrap();
        out
    }

    /// A JPEG cut off inside its picture data, as by a download that didn't finish, is
    /// refused: the decoder would paint what is missing grey and call it whole. A whole
    /// one is read, also with data after its end, as a phone's motion photo carries.
    #[test]
    fn a_jpeg_cut_off_is_refused_not_stored_grey() {
        let full = jpeg(400, 300);
        assert!(prepare(&full).is_ok());
        for keep in [full.len() / 2, full.len() - 40] {
            let r = prepare(&full[..keep]).map(|p| format!("kept, {} x {}", p.width, p.height));
            assert!(r.as_ref().is_err_and(|e| e.contains("cut off")), "{keep} of {} bytes: {r:?}", full.len());
        }
        let mut trailer = full.clone();
        trailer.extend_from_slice(b"\0\0\0\x18ftypmp42 and the video after it");
        assert!(prepare(&trailer).is_ok());
        // A thumbnail's own end marker, in the EXIF part, doesn't make a cut file whole.
        let with_thumb = [&full[..2], &b"\xFF\xE1\x00\x0CExif\0\0\xFF\xD8\xFF\xD9"[..], &full[2..]].concat();
        assert!(prepare(&with_thumb).is_ok());
        assert!(prepare(&with_thumb[..with_thumb.len() / 2]).unwrap_err().contains("cut off"));
    }

    /// A file can claim any canvas. One more than 16,384 pixels on a side is refused
    /// before its pixels are read; one of exactly that is read.
    #[test]
    fn a_canvas_longer_than_the_limit_on_a_side_is_refused() {
        assert!(prepare(&png(16_384, 1)).is_ok());
        assert!(prepare(&png(1, 16_384)).is_ok());
        assert!(prepare(&png(16_385, 1)).is_err());
        assert!(prepare(&png(1, 16_385)).is_err());
        // Said as too large, not as something Geniuz can't read.
        for (w, h) in [(16_385, 1), (1, 16_385)] {
            let e = prepare(&png(w, h)).unwrap_err();
            assert!(e.contains("too large"), "{w} x {h}: {e}");
        }
    }

    #[test]
    fn a_data_address_gives_back_its_bytes() {
        let src = png(40, 30);
        let url = data_url("image/png", &src);
        assert!(url.starts_with("data:image/png;base64,"));
        assert_eq!(from_data_url(&url).unwrap(), src);
        for bad in ["", "hello", "data:image/png,plain", "data:image/png;base64,***"] {
            assert!(from_data_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_read_stops_at_the_limit_and_says_so() {
        use std::io::Read;
        assert_eq!(read_capped(&b"abc"[..]).unwrap(), b"abc");
        let over = std::io::repeat(7).take(MAX_INPUT_BYTES as u64 + 10);
        assert!(read_capped(over).unwrap_err().contains("over 40 MB"));
        let exactly = std::io::repeat(7).take(MAX_INPUT_BYTES as u64);
        assert_eq!(read_capped(exactly).unwrap().len(), MAX_INPUT_BYTES);
        assert!(from_data_url(&format!("data:image/png;base64,{}", "A".repeat(MAX_INPUT_BYTES * 2))).unwrap_err().contains("over 40 MB"));
    }

    #[test]
    fn tokens_count_28_pixel_patches() {
        assert_eq!(tokens(1568, 980), 56 * 35);
        assert_eq!(tokens(1, 1), 1);
        assert_eq!(tokens(29, 28), 2);
    }
}
