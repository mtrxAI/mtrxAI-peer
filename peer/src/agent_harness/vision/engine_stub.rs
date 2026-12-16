//! Stand-in when the peer is built without `vision-onnx`: only external endpoints and paired
//! peers serve vision requests.

use crate::agent_harness::config::VisionConfig;
use image::RgbImage;
use mtrxai_protocol::vision::{DetectResponse, OcrResponse};
use serde_json::{json, Value};

pub const COMPILED: bool = false;
const MSG: &str = "this peer was built without the ONNX vision engines";

pub fn supported(_: &VisionConfig) -> bool {
    false
}

pub async fn status(_: &VisionConfig) -> Value {
    json!({"compiled": false, "supported": false})
}

pub async fn prepare(_: &VisionConfig) -> Result<(), String> {
    Err(MSG.into())
}

pub async fn detect_local(
    _: &VisionConfig,
    _: RgbImage,
    _: Option<f32>,
    _: Option<usize>,
    _: Vec<String>,
) -> Result<DetectResponse, String> {
    Err(MSG.into())
}

pub async fn ocr_local(_: &VisionConfig, _: RgbImage) -> Result<OcrResponse, String> {
    Err(MSG.into())
}
