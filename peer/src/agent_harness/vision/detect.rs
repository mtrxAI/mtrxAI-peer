//! RF-DETR post-processing: per-query sigmoid scores over COCO classes, centre boxes → corner
//! boxes, threshold, class filter and a light per-class NMS (DETR rarely needs it, but int8
//! models can emit near-duplicates).

use super::catalog::coco_label;
use mtrxai_protocol::vision::Detection;

pub const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const STD: [f32; 3] = [0.229, 0.224, 0.225];
const NMS_IOU: f32 = 0.7;

/// `boxes`: `queries × 4` (cx, cy, w, h normalized); `logits`: `queries × classes`.
pub fn decode(
    boxes: &[f32],
    logits: &[f32],
    classes: usize,
    threshold: f32,
    max: usize,
    only: &[String],
) -> Vec<Detection> {
    let queries = boxes.len() / 4;
    let mut out: Vec<Detection> = Vec::new();
    for q in 0..queries.min(logits.len() / classes.max(1)) {
        let row = &logits[q * classes..(q + 1) * classes];
        let (best, logit) = row
            .iter()
            .enumerate()
            .fold((0usize, f32::MIN), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
        let score = super::img::sigmoid(logit);
        if score < threshold {
            continue;
        }
        // Index 0 and the COCO gaps are "no object" classes: a query whose best class is one of
        // them is not a detection (taking the runner-up would invent objects).
        let Some(label) = coco_label(best) else { continue };
        if !only.is_empty() && !only.iter().any(|c| c.eq_ignore_ascii_case(label)) {
            continue;
        }
        let b = &boxes[q * 4..q * 4 + 4];
        let (x0, y0) = ((b[0] - b[2] / 2.0).clamp(0.0, 1.0), (b[1] - b[3] / 2.0).clamp(0.0, 1.0));
        let (x1, y1) = ((b[0] + b[2] / 2.0).clamp(0.0, 1.0), (b[1] + b[3] / 2.0).clamp(0.0, 1.0));
        if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
            continue;
        }
        out.push(Detection {
            label: label.to_string(),
            score,
            bbox: [x0, y0, x1 - x0, y1 - y0],
        });
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for d in out {
        if kept
            .iter()
            .any(|k| k.label == d.label && iou(&k.bbox, &d.bbox) > NMS_IOU)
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
    use super::*;

    fn logits_for(class: usize, logit: f32) -> Vec<f32> {
        let mut v = vec![-10.0; 91];
        v[class] = logit;
        v
    }

    #[test]
    fn decodes_threshold_labels_and_boxes() {
        let boxes = [0.5, 0.5, 0.2, 0.4, 0.1, 0.1, 0.1, 0.1, 0.5, 0.5, 0.2, 0.4];
        let mut logits = logits_for(6, 3.0); // bus, 0.95
        logits.extend(logits_for(1, -2.0)); // person, below threshold
        logits.extend(logits_for(6, 2.0)); // duplicate bus, suppressed
        let d = decode(&boxes, &logits, 91, 0.5, 10, &[]);
        let mut bg = logits_for(0, 5.0);
        bg[87] = 3.0; // runner-up must not surface
        assert!(decode(&boxes[..4], &bg, 91, 0.5, 10, &[]).is_empty());
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].label, "bus");
        assert!((d[0].bbox[0] - 0.4).abs() < 1e-5 && (d[0].bbox[3] - 0.4).abs() < 1e-5);
        assert!(decode(&boxes, &logits, 91, 0.5, 10, &["person".into()]).is_empty());
    }

    #[test]
    fn iou_basics() {
        assert!((iou(&[0.0, 0.0, 1.0, 1.0], &[0.0, 0.0, 1.0, 1.0]) - 1.0).abs() < 1e-6);
        assert_eq!(iou(&[0.0, 0.0, 0.1, 0.1], &[0.5, 0.5, 0.1, 0.1]), 0.0);
    }
}
