//! Image decoding and tensor preparation shared by the detection and OCR engines.

use base64::Engine;
use image::imageops::FilterType;
use image::RgbImage;

/// Decode a base64 image (raw or `data:` URL) into RGB pixels.
pub fn decode_rgb(b64: &str) -> Result<RgbImage, String> {
    let raw = match b64.find("base64,") {
        Some(i) if b64.starts_with("data:") => &b64[i + 7..],
        _ => b64,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw.trim().as_bytes())
        .map_err(|_| "image is not valid base64".to_string())?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("unsupported image: {e}"))?;
    if img.width() < 8 || img.height() < 8 {
        return Err("image is too small".into());
    }
    if img.width() > 8192 || img.height() > 8192 {
        return Err("image is too large (max 8192 px per side)".into());
    }
    Ok(img.to_rgb8())
}

/// Raw base64 payload (without any `data:` prefix) and its MIME type.
pub fn split_data_url<'a>(b64: &'a str, mime: Option<&'a str>) -> (&'a str, String) {
    if let (true, Some(i)) = (b64.starts_with("data:"), b64.find(";base64,")) {
        return (&b64[i + 8..], b64[5..i].to_string());
    }
    (
        b64,
        mime.filter(|m| m.starts_with("image/"))
            .unwrap_or("image/jpeg")
            .to_string(),
    )
}

/// Resize to `w`×`h` and lay out as a 1×3×h×w float tensor (`[x/255 - mean] / std`).
/// `bgr` swaps the channel order (PaddleOCR models are trained on BGR).
pub fn to_chw(img: &RgbImage, w: u32, h: u32, mean: [f32; 3], std: [f32; 3], bgr: bool) -> Vec<f32> {
    let resized;
    let src = if img.width() == w && img.height() == h {
        img
    } else {
        resized = image::imageops::resize(img, w, h, FilterType::Triangle);
        &resized
    };
    let plane = (w * h) as usize;
    let mut out = vec![0f32; 3 * plane];
    for (i, px) in src.pixels().enumerate() {
        for c in 0..3 {
            let ch = if bgr { 2 - c } else { c };
            out[c * plane + i] = (px[ch] as f32 / 255.0 - mean[c]) / std[c];
        }
    }
    out
}

/// Scale to fit a `size`×`size` square keeping the aspect ratio, pad with grey (114) and lay out
/// as a 1×3×size×size tensor in `[0, 1]`. Returns the data, the scale and the x/y padding.
pub fn letterbox_chw(img: &RgbImage, size: u32) -> (Vec<f32>, f32, f32, f32) {
    let scale = (size as f32 / img.width() as f32).min(size as f32 / img.height() as f32);
    let nw = ((img.width() as f32 * scale).round() as u32).clamp(1, size);
    let nh = ((img.height() as f32 * scale).round() as u32).clamp(1, size);
    let resized = image::imageops::resize(img, nw, nh, FilterType::Triangle);
    let (px, py) = ((size - nw) / 2, (size - nh) / 2);
    let plane = (size * size) as usize;
    let mut out = vec![114.0 / 255.0; 3 * plane];
    for (x, y, p) in resized.enumerate_pixels() {
        let i = ((y + py) * size + x + px) as usize;
        for c in 0..3 {
            out[c * plane + i] = p[c] as f32 / 255.0;
        }
    }
    (out, scale, px as f32, py as f32)
}

pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_b64(w: u32, h: u32) -> String {
        let img = RgbImage::from_pixel(w, h, image::Rgb([255, 0, 0]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    }

    #[test]
    fn decodes_raw_and_data_urls() {
        let b = png_b64(16, 12);
        assert_eq!(decode_rgb(&b).unwrap().dimensions(), (16, 12));
        let d = format!("data:image/png;base64,{b}");
        assert_eq!(decode_rgb(&d).unwrap().dimensions(), (16, 12));
        assert!(decode_rgb("not base64!").is_err());
        assert!(decode_rgb(&png_b64(4, 4)).is_err());
        assert_eq!(split_data_url(&d, None).1, "image/png");
        assert_eq!(split_data_url(&b, Some("image/webp")).1, "image/webp");
    }

    #[test]
    fn letterbox_pads_the_short_side() {
        let img = RgbImage::from_pixel(40, 20, image::Rgb([255, 255, 255]));
        let (data, scale, px, py) = letterbox_chw(&img, 20);
        assert_eq!((scale, px, py), (0.5, 0.0, 5.0));
        assert_eq!(data.len(), 3 * 400);
        assert!((data[0] - 114.0 / 255.0).abs() < 1e-6); // top padding
        assert!((data[10 * 20 + 10] - 1.0).abs() < 1e-6); // image centre
    }

    #[test]
    fn chw_layout_and_channel_order() {
        let img = RgbImage::from_pixel(2, 2, image::Rgb([255, 0, 0]));
        let rgb = to_chw(&img, 2, 2, [0.0; 3], [1.0; 3], false);
        assert_eq!(&rgb[0..4], &[1.0; 4]);
        assert_eq!(&rgb[8..12], &[0.0; 4]);
        let bgr = to_chw(&img, 2, 2, [0.0; 3], [1.0; 3], true);
        assert_eq!(&bgr[0..4], &[0.0; 4]);
        assert_eq!(&bgr[8..12], &[1.0; 4]);
    }
}
