//! PP-OCR (DBNet detector + CTC recognizer) pre/post-processing.
//!
//! The detector outputs a text-probability map; connected regions above `BIN_THRESH` whose mean
//! probability passes `BOX_THRESH` become text boxes, grown by the DB "unclip" distance. Boxes are
//! axis-aligned (good for camera text held roughly level). Each box is cropped from the original
//! image, resized to height 48 and decoded greedily with the model's character dictionary.

use image::imageops::FilterType;
use image::RgbImage;

pub const DET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const DET_STD: [f32; 3] = [0.229, 0.224, 0.225];
pub const REC_MEAN: [f32; 3] = [0.5, 0.5, 0.5];
pub const REC_STD: [f32; 3] = [0.5, 0.5, 0.5];
pub const DET_LIMIT: u32 = 960;
pub const REC_HEIGHT: u32 = 48;
const REC_MAX_WIDTH: u32 = 1600;
const BIN_THRESH: f32 = 0.3;
const BOX_THRESH: f32 = 0.6;
const UNCLIP_RATIO: f32 = 1.5;
const MIN_PIXELS: usize = 10;
pub const MAX_LINES: usize = 200;
/// Lines below this recognizer confidence are dropped.
pub const MIN_LINE_SCORE: f32 = 0.5;

/// Detector input size: long side at most `DET_LIMIT`, both sides multiples of 32.
pub fn det_input_size(w: u32, h: u32) -> (u32, u32) {
    let r = (DET_LIMIT as f32 / w.max(h) as f32).min(1.0);
    let round = |v: u32| (((v as f32 * r) / 32.0).round() as u32 * 32).max(32);
    (round(w), round(h))
}

/// A text region in normalized corner coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub score: f32,
}

/// Text regions from the detector's probability map (`w`×`h`, row-major).
pub fn find_text_boxes(prob: &[f32], w: usize, h: usize) -> Vec<TextBox> {
    let mut seen = vec![false; w * h];
    let mut stack: Vec<usize> = Vec::new();
    let mut boxes = Vec::new();
    for start in 0..w * h {
        if seen[start] || prob[start] <= BIN_THRESH {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let (mut n, mut sum) = (0usize, 0f32);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            n += 1;
            sum += prob[i];
            let mut push = |j: usize| {
                if !seen[j] && prob[j] > BIN_THRESH {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < h {
                push(i + w);
            }
        }
        let score = sum / n as f32;
        if n < MIN_PIXELS || score < BOX_THRESH {
            continue;
        }
        let (bw, bh) = ((x1 + 1 - x0) as f32, (y1 + 1 - y0) as f32);
        if bw.min(bh) < 2.0 {
            continue;
        }
        let d = bw * bh * UNCLIP_RATIO / (2.0 * (bw + bh));
        boxes.push(TextBox {
            x0: ((x0 as f32 - d) / w as f32).clamp(0.0, 1.0),
            y0: ((y0 as f32 - d) / h as f32).clamp(0.0, 1.0),
            x1: ((x1 as f32 + 1.0 + d) / w as f32).clamp(0.0, 1.0),
            y1: ((y1 as f32 + 1.0 + d) / h as f32).clamp(0.0, 1.0),
            score,
        });
    }
    sort_reading_order(&mut boxes);
    boxes.truncate(MAX_LINES);
    boxes
}

/// Top to bottom; boxes whose vertical centres are within half a line are ordered left to right.
pub fn sort_reading_order(boxes: &mut [TextBox]) {
    boxes.sort_by(|a, b| (a.y0 + a.y1).total_cmp(&(b.y0 + b.y1)));
    let n = boxes.len();
    for i in 0..n {
        for j in (1..n - i).rev() {
            let (a, b) = (boxes[j - 1], boxes[j]);
            let line_h = ((a.y1 - a.y0).min(b.y1 - b.y0)) / 2.0;
            let same_line = ((a.y0 + a.y1) / 2.0 - (b.y0 + b.y1) / 2.0).abs() < line_h;
            if same_line && b.x0 < a.x0 {
                boxes.swap(j - 1, j);
            }
        }
    }
}

/// Crop a text box and resize it to the recognizer input (height 48, width by aspect).
pub fn crop_for_rec(img: &RgbImage, b: &TextBox) -> Option<RgbImage> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x = (b.x0 * w).floor().max(0.0) as u32;
    let y = (b.y0 * h).floor().max(0.0) as u32;
    let cw = ((b.x1 * w).ceil() as u32).min(img.width()).saturating_sub(x);
    let ch = ((b.y1 * h).ceil() as u32).min(img.height()).saturating_sub(y);
    if cw < 2 || ch < 2 {
        return None;
    }
    let crop = image::imageops::crop_imm(img, x, y, cw, ch).to_image();
    let tw = ((REC_HEIGHT as f32 * cw as f32 / ch as f32).ceil() as u32).clamp(16, REC_MAX_WIDTH);
    Some(image::imageops::resize(&crop, tw, REC_HEIGHT, FilterType::Triangle))
}

/// Greedy CTC decoding: argmax per step, collapse repeats, drop blank (index 0).
/// `dict[i - 1]` is the character of class `i`. Returns the text and its mean confidence.
pub fn ctc_decode(probs: &[f32], classes: usize, dict: &[String]) -> (String, f32) {
    let mut text = String::new();
    let (mut last, mut sum, mut n) = (0usize, 0f32, 0usize);
    for step in probs.chunks(classes) {
        let (idx, p) = step
            .iter()
            .enumerate()
            .fold((0usize, f32::MIN), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
        if idx != 0 && idx != last {
            if let Some(c) = dict.get(idx - 1) {
                text.push_str(c);
                sum += p;
                n += 1;
            }
        }
        last = idx;
    }
    (text.trim().to_string(), if n == 0 { 0.0 } else { sum / n as f32 })
}

/// Character list from a PaddleOCR `inference.yml` (`PostProcess.character_dict`) plus the
/// trailing space class the models are exported with.
pub fn parse_dict(yml: &str) -> Result<Vec<String>, String> {
    let v: serde_yaml::Value = serde_yaml::from_str(yml).map_err(|e| format!("bad OCR config: {e}"))?;
    let list = v
        .get("PostProcess")
        .and_then(|p| p.get("character_dict"))
        .and_then(|d| d.as_sequence())
        .ok_or("OCR config has no character_dict")?;
    let mut dict: Vec<String> = list
        .iter()
        .map(|c| match c {
            serde_yaml::Value::String(s) => s.clone(),
            serde_yaml::Value::Number(n) => n.to_string(),
            serde_yaml::Value::Bool(b) => b.to_string(),
            other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
        })
        .collect();
    dict.push(" ".to_string());
    Ok(dict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn det_size_is_multiple_of_32_and_capped() {
        assert_eq!(det_input_size(640, 360), (640, 352));
        let (w, h) = det_input_size(4000, 3000);
        assert!(w <= 960 + 16 && w % 32 == 0 && h % 32 == 0);
        assert_eq!(det_input_size(10, 10), (32, 32));
    }

    #[test]
    fn finds_two_lines_in_reading_order() {
        let (w, h) = (40, 20);
        let mut p = vec![0f32; w * h];
        for y in 12..16 {
            for x in 2..20 {
                p[y * w + x] = 0.9;
            }
        }
        for y in 3..7 {
            for x in 25..38 {
                p[y * w + x] = 0.9;
            }
        }
        for y in 3..7 {
            for x in 2..12 {
                p[y * w + x] = 0.9;
            }
        }
        // weak blob, dropped by BOX_THRESH
        p[18 * w + 30] = 0.4;
        let b = find_text_boxes(&p, w, h);
        assert_eq!(b.len(), 3);
        assert!(b[0].x0 < b[1].x0, "same line: left first");
        assert!(b[2].y0 > b[0].y0, "lower line last");
        assert!(b[0].x0 < 2.0 / w as f32, "unclip grows the box");
    }

    #[test]
    fn ctc_collapses_repeats_and_blanks() {
        let dict: Vec<String> = ["a", "b", " "].iter().map(|s| s.to_string()).collect();
        let classes = 4;
        let steps = [1, 1, 0, 1, 2, 2, 3, 2];
        let mut probs = vec![0f32; steps.len() * classes];
        for (t, &c) in steps.iter().enumerate() {
            probs[t * classes + c] = 0.9;
        }
        let (text, score) = ctc_decode(&probs, classes, &dict);
        assert_eq!(text, "aab b");
        assert!((score - 0.9).abs() < 1e-6);
    }

    #[test]
    fn parses_paddle_dict() {
        let yml = "PostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - '0'\n  - A\n  - ''''\n  - \\\n";
        let d = parse_dict(yml).unwrap();
        assert_eq!(d, vec!["0", "A", "'", "\\", " "]);
    }
}
