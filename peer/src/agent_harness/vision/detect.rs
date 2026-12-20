//! Detection post-processing.
//!
//! - DETR family (RF-DETR, D-FINE, RT-DETR): per-query sigmoid scores, centre boxes → corner
//!   boxes, threshold, class filter and a light per-class NMS (DETR rarely needs it, but int8
//!   models can emit near-duplicates).
//! - YOLO-style heads: `(4 + classes) × anchors` (or transposed, with an optional objectness
//!   column), boxes in letterboxed input pixels, per-class NMS.

use super::catalog::DetectModel;
use mtrxai_protocol::vision::Detection;

pub const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const STD: [f32; 3] = [0.229, 0.224, 0.225];
const DETR_NMS_IOU: f32 = 0.7;
const YOLO_NMS_IOU: f32 = 0.45;
/// Candidates kept before NMS (YOLO heads have thousands of anchors).
const MAX_CANDIDATES: usize = 2000;

/// Request-level filters.
pub struct Filter<'a> {
    pub threshold: f32,
    pub max: usize,
    pub only: &'a [String],
}

impl Filter<'_> {
    fn wants(&self, label: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|c| c.eq_ignore_ascii_case(label))
    }
}

fn push_box(out: &mut Vec<Detection>, label: String, score: f32, cx: f32, cy: f32, w: f32, h: f32) {
    let (x0, y0) = (
        (cx - w / 2.0).clamp(0.0, 1.0),
        (cy - h / 2.0).clamp(0.0, 1.0),
    );
    let (x1, y1) = (
        (cx + w / 2.0).clamp(0.0, 1.0),
        (cy + h / 2.0).clamp(0.0, 1.0),
    );
    if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
        return;
    }
    out.push(Detection {
        label,
        score,
        bbox: [x0, y0, x1 - x0, y1 - y0],
    });
}

/// `boxes`: `queries × 4` (cx, cy, w, h normalized); `logits`: `queries × classes`.
pub fn decode_detr(
    boxes: &[f32],
    logits: &[f32],
    classes: usize,
    model: &DetectModel,
    f: &Filter,
) -> Vec<Detection> {
    let queries = boxes.len() / 4;
    let mut out: Vec<Detection> = Vec::new();
    for q in 0..queries.min(logits.len() / classes.max(1)) {
        let row = &logits[q * classes..(q + 1) * classes];
        let (best, logit) =
            row.iter().enumerate().fold(
                (0usize, f32::MIN),
                |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc },
            );
        let score = super::img::sigmoid(logit);
        if score < f.threshold {
            continue;
        }
        // "No object" classes (RF-DETR's index 0 and the COCO gaps): a query whose best class is
        // one of them is not a detection (taking the runner-up would invent objects).
        let Some(label) = model.label(best) else {
            continue;
        };
        if !f.wants(&label) {
            continue;
        }
        let b = &boxes[q * 4..q * 4 + 4];
        push_box(&mut out, label, score, b[0], b[1], b[2], b[3]);
    }
    nms(out, DETR_NMS_IOU, f.max)
}

/// Letterbox geometry: the image was scaled by `scale` and padded by `pad_x`/`pad_y` (input
/// pixels) into a `size`×`size` square.
#[derive(Debug, Clone, Copy)]
pub struct Letterbox {
    pub size: u32,
    pub scale: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub width: u32,
    pub height: u32,
}

/// YOLO head output with `shape` `[1, a, b]` (either orientation). Classes are inferred from
/// the model's labels when known, else from the shape (no objectness column).
pub fn decode_yolo(
    out: &[f32],
    shape: &[i64],
    model: &DetectModel,
    lb: &Letterbox,
    f: &Filter,
) -> Vec<Detection> {
    let dims: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
    let (a, b) = match dims.as_slice() {
        [_, a, b] => (*a, *b),
        [a, b] => (*a, *b),
        _ => return Vec::new(),
    };
    let named = model.labels.iter().filter(|s| !s.is_empty()).count();
    let fits = |n: usize| named > 0 && (n == named + 4 || n == named + 5);
    // Attribute rows match the labels, else they are the short side (84 vs 8400).
    let channels_first = if fits(a) != fits(b) { fits(a) } else { a <= b };
    let (attrs, anchors) = if channels_first { (a, b) } else { (b, a) };
    if attrs < 5 || out.len() < attrs * anchors {
        return Vec::new();
    }
    // Objectness column when the labels say there is one more attribute than 4 + classes.
    let objectness = named > 0 && attrs == named + 5;
    let first_class = if objectness { 5 } else { 4 };
    let classes = attrs - first_class;
    let at = |i: usize, k: usize| {
        if channels_first {
            out[k * anchors + i]
        } else {
            out[i * attrs + k]
        }
    };
    let mut cands: Vec<Detection> = Vec::new();
    for i in 0..anchors {
        let obj = if objectness { at(i, 4) } else { 1.0 };
        let (best, mut score) =
            (0..classes)
                .map(|c| (c, at(i, first_class + c)))
                .fold(
                    (0usize, f32::MIN),
                    |acc, v| if v.1 > acc.1 { v } else { acc },
                );
        score *= obj;
        if score < f.threshold {
            continue;
        }
        let Some(label) = model.label(best) else {
            continue;
        };
        if !f.wants(&label) {
            continue;
        }
        let (cx, cy, w, h) = (at(i, 0), at(i, 1), at(i, 2), at(i, 3));
        // Input pixels → original image, normalized.
        let to_x = |v: f32| (v - lb.pad_x) / lb.scale / lb.width as f32;
        let to_y = |v: f32| (v - lb.pad_y) / lb.scale / lb.height as f32;
        push_box(
            &mut cands,
            label,
            score,
            to_x(cx),
            to_y(cy),
            w / lb.scale / lb.width as f32,
            h / lb.scale / lb.height as f32,
        );
    }
    cands.sort_by(|a, b| b.score.total_cmp(&a.score));
    cands.truncate(MAX_CANDIDATES);
    nms(cands, YOLO_NMS_IOU, f.max)
}

fn nms(mut out: Vec<Detection>, threshold: f32, max: usize) -> Vec<Detection> {
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for d in out {
        if kept
            .iter()
            .any(|k| k.label == d.label && iou(&k.bbox, &d.bbox) > threshold)
        {
            continue;
        }
        kept.push(d);
        if kept.len() >= max {
            break;
        }
    }
    kept
}

pub fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let ix = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let iy = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if ix <= 0.0 || iy <= 0.0 {
        return 0.0;
    }
    let inter = ix * iy;
    inter / (a[2] * a[3] + b[2] * b[3] - inter)
}

#[cfg(test)]
mod tests {
    use super::super::catalog::{self, coco80_labels};
    use super::*;

    fn logits_for(class: usize, logit: f32) -> Vec<f32> {
        let mut v = vec![-10.0; 91];
        v[class] = logit;
        v
    }

    fn rfdetr() -> DetectModel {
        catalog::builtin_detect_models().remove(0)
    }

    fn filter(only: &[String]) -> Filter<'_> {
        Filter {
            threshold: 0.5,
            max: 10,
            only,
        }
    }

    #[test]
    fn decodes_threshold_labels_and_boxes() {
        let m = rfdetr();
        let boxes = [0.5, 0.5, 0.2, 0.4, 0.1, 0.1, 0.1, 0.1, 0.5, 0.5, 0.2, 0.4];
        let mut logits = logits_for(6, 3.0); // bus, 0.95
        logits.extend(logits_for(1, -2.0)); // person, below threshold
        logits.extend(logits_for(6, 2.0)); // duplicate bus, suppressed
        let d = decode_detr(&boxes, &logits, 91, &m, &filter(&[]));
        let mut bg = logits_for(0, 5.0);
        bg[87] = 3.0; // runner-up must not surface
        assert!(decode_detr(&boxes[..4], &bg, 91, &m, &filter(&[])).is_empty());
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].label, "bus");
        assert!((d[0].bbox[0] - 0.4).abs() < 1e-5 && (d[0].bbox[3] - 0.4).abs() < 1e-5);
        let only = vec!["person".to_string()];
        assert!(decode_detr(&boxes, &logits, 91, &m, &filter(&only)).is_empty());
    }

    #[test]
    fn unnamed_classes_get_numbers() {
        let mut m = rfdetr();
        m.labels.clear();
        let d = decode_detr(
            &[0.5, 0.5, 0.2, 0.2],
            &[-5.0, 4.0, -5.0],
            3,
            &m,
            &filter(&[]),
        );
        assert_eq!(d[0].label, "class 1");
    }

    #[test]
    fn decodes_yolo_heads_both_orientations() {
        let mut m = rfdetr();
        m.labels = coco80_labels();
        // 2 anchors, 84 attributes: anchor 0 is a dog (class 16) at the image centre.
        let attrs = 84;
        let mut rows = vec![vec![0f32; attrs]; 2];
        rows[0][..4].copy_from_slice(&[320.0, 320.0, 64.0, 128.0]);
        rows[0][4 + 16] = 0.9;
        rows[1][4 + 2] = 0.1;
        // 640×320 image letterboxed into 640: scale 1, pad_y 160.
        let lb = Letterbox {
            size: 640,
            scale: 1.0,
            pad_x: 0.0,
            pad_y: 160.0,
            width: 640,
            height: 320,
        };
        let anchors_first: Vec<f32> = rows.iter().flatten().copied().collect();
        let channels_first: Vec<f32> = (0..attrs)
            .flat_map(|k| rows.iter().map(move |r| r[k]))
            .collect();
        for (data, shape) in [(anchors_first, [1, 2, 84]), (channels_first, [1, 84, 2])] {
            let d = decode_yolo(&data, &shape, &m, &lb, &filter(&[]));
            assert_eq!(d.len(), 1, "{shape:?}");
            assert_eq!(d[0].label, "dog");
            let b = d[0].bbox;
            assert!(
                (b[0] - 0.45).abs() < 1e-5 && (b[1] - 0.3).abs() < 1e-5,
                "{b:?}"
            );
            assert!(
                (b[2] - 0.1).abs() < 1e-5 && (b[3] - 0.4).abs() < 1e-5,
                "{b:?}"
            );
        }
    }

    #[test]
    fn yolo_objectness_column() {
        let mut m = rfdetr();
        m.labels = vec!["a".into(), "b".into()];
        // 1 anchor × (5 + 2): objectness 0.5 × class 0.9 = 0.45 < 0.5 threshold.
        let row = [10.0, 10.0, 4.0, 4.0, 0.5, 0.9, 0.1];
        let lb = Letterbox {
            size: 20,
            scale: 1.0,
            pad_x: 0.0,
            pad_y: 0.0,
            width: 20,
            height: 20,
        };
        assert!(decode_yolo(&row, &[1, 1, 7], &m, &lb, &filter(&[])).is_empty());
        let row = [10.0, 10.0, 4.0, 4.0, 1.0, 0.9, 0.1];
        assert_eq!(
            decode_yolo(&row, &[1, 1, 7], &m, &lb, &filter(&[]))[0].label,
            "a"
        );
    }

    #[test]
    fn iou_basics() {
        assert!((iou(&[0.0, 0.0, 1.0, 1.0], &[0.0, 0.0, 1.0, 1.0]) - 1.0).abs() < 1e-6);
        assert_eq!(iou(&[0.0, 0.0, 0.1, 0.1], &[0.5, 0.5, 0.1, 0.1]), 0.0);
    }
}
