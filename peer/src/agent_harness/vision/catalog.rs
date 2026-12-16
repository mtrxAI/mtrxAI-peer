//! Pinned downloads for the built-in vision engines: ONNX Runtime per platform and the models.
//! Every file has a fixed URL (immutable commit / release) and a SHA-256 checked after download.

/// ONNX Runtime release loaded at run time (the `ort` crate needs API 22 or newer; 1.22 has a
/// bug with RF-DETR's quantized graph, 1.29 does not).
pub const ORT_VERSION: &str = "1.29.0";

pub struct RuntimeArchive {
    pub url: &'static str,
    pub sha256: &'static str,
    /// Library path inside the archive.
    pub lib_path: &'static str,
}

/// Prebuilt ONNX Runtime for this OS/arch, if Microsoft publishes one (no Intel macOS build
/// since 1.27: set `vision.ort_library` there, or let the phone use another peer).
pub fn runtime_archive() -> Option<RuntimeArchive> {
    let (url, sha256, lib_path) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-linux-x64-1.29.0.tgz",
            "c3fddc4f139a045b0c4902c57410f0694f1c2fdf9b6939fbe38b1aeae7cd14ba",
            "onnxruntime-linux-x64-1.29.0/lib/libonnxruntime.so.1.29.0",
        ),
        ("linux", "aarch64") => (
            "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-linux-aarch64-1.29.0.tgz",
            "e1799098ebc054b370f6176a450f158720f297818c613e5dc99b92e2ec82346f",
            "onnxruntime-linux-aarch64-1.29.0/lib/libonnxruntime.so.1.29.0",
        ),
        ("macos", "aarch64") => (
            "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-osx-arm64-1.29.0.tgz",
            "d0706fc34f315d8c88639d0a8c81f2e09e815f282cabed3493c06a054352cf92",
            "onnxruntime-osx-arm64-1.29.0/lib/libonnxruntime.1.29.0.dylib",
        ),
        ("windows", "x86_64") => (
            "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-win-x64-1.29.0.zip",
            "c9b4b7086b529ad814f428c1bad028e20a25d7dc0699836775faace4ab5b78b2",
            "onnxruntime-win-x64-1.29.0/lib/onnxruntime.dll",
        ),
        ("windows", "aarch64") => (
            "https://github.com/microsoft/onnxruntime/releases/download/v1.29.0/onnxruntime-win-arm64-1.29.0.zip",
            "a094a49c3ced0f9fca554647cc7566ae99d93a63a8ce6bf47975561c2de7608e",
            "onnxruntime-win-arm64-1.29.0/lib/onnxruntime.dll",
        ),
        _ => return None,
    };
    Some(RuntimeArchive { url, sha256, lib_path })
}

pub struct ModelFile {
    /// File name in the models folder.
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub struct DetectModel {
    pub id: &'static str,
    pub name: &'static str,
    pub license: &'static str,
    pub onnx: ModelFile,
    /// Square input size.
    pub input: u32,
}

pub struct OcrModel {
    pub id: &'static str,
    pub name: &'static str,
    pub license: &'static str,
    pub det: ModelFile,
    pub rec: ModelFile,
    /// `inference.yml` of the recognizer (holds the character dictionary).
    pub rec_config: ModelFile,
}

pub fn detect_models() -> Vec<DetectModel> {
    vec![
        DetectModel {
            id: "rfdetr-nano-int8",
            name: "RF-DETR Nano (COCO, int8)",
            license: "Apache-2.0",
            onnx: ModelFile {
                file: "rfdetr-nano-int8.onnx",
                url: "https://huggingface.co/onnx-community/rfdetr_nano-ONNX/resolve/eae21cee0687a91bcf9fa071605c48d7705d2d91/onnx/model_int8.onnx",
                sha256: "b7ac65b911fdb07b2f3f17b4a4e3bfada76e202f8b9c536b91159945c9fea7e1",
                bytes: 28_825_949,
            },
            input: 384,
        },
        DetectModel {
            id: "rfdetr-nano",
            name: "RF-DETR Nano (COCO, fp32)",
            license: "Apache-2.0",
            onnx: ModelFile {
                file: "rfdetr-nano.onnx",
                url: "https://huggingface.co/onnx-community/rfdetr_nano-ONNX/resolve/eae21cee0687a91bcf9fa071605c48d7705d2d91/onnx/model.onnx",
                sha256: "9cbac6b11ce34a03034e4d5a24cfac5f18632fd6761d1311dd640232088d7fee",
                bytes: 108_074_865,
            },
            input: 384,
        },
        DetectModel {
            id: "rfdetr-small-int8",
            name: "RF-DETR Small (COCO, int8)",
            license: "Apache-2.0",
            onnx: ModelFile {
                file: "rfdetr-small-int8.onnx",
                url: "https://huggingface.co/onnx-community/rfdetr_small-ONNX/resolve/63463b68b200177d1fea7015f11f3cebb0ba4eeb/onnx/model_int8.onnx",
                sha256: "28b2ef4ccba4654e064027c6416cc53ac4ba5989c593bd2cbf3313f17c434ea4",
                bytes: 31_045_886,
            },
            input: 512,
        },
    ]
}

pub fn ocr_models() -> Vec<OcrModel> {
    vec![OcrModel {
        id: "ppocrv5-mobile-en",
        name: "PP-OCRv5 mobile (English)",
        license: "Apache-2.0",
        det: ModelFile {
            file: "ppocrv5-mobile-det.onnx",
            url: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx",
            sha256: "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d",
            bytes: 4_826_518,
        },
        rec: ModelFile {
            file: "ppocrv5-mobile-rec-en.onnx",
            url: "https://huggingface.co/PaddlePaddle/en_PP-OCRv5_mobile_rec_onnx/resolve/3fafbc3b5dcf93dd72add9f48368be8a3a2cd33b/inference.onnx",
            sha256: "b5f833dfc5d0eb71da397b4efa06ebeee9b431b690a47d6af40d77d8eabc557f",
            bytes: 7_848_423,
        },
        rec_config: ModelFile {
            file: "ppocrv5-mobile-rec-en.yml",
            url: "https://huggingface.co/PaddlePaddle/en_PP-OCRv5_mobile_rec_onnx/resolve/3fafbc3b5dcf93dd72add9f48368be8a3a2cd33b/inference.yml",
            sha256: "27e91d0582f40168aa218303c76e184bc78fa7a5d105aad0cfbad8458b441067",
            bytes: 3_964,
        },
    }]
}

pub fn detect_model(id: &str) -> Option<DetectModel> {
    detect_models().into_iter().find(|m| m.id == id)
}

pub fn ocr_model(id: &str) -> Option<OcrModel> {
    ocr_models().into_iter().find(|m| m.id == id)
}

/// COCO labels by RF-DETR class index (index 0 and the COCO gaps are unused).
pub fn coco_label(idx: usize) -> Option<&'static str> {
    const L: [&str; 91] = [
        "",
        "person",
        "bicycle",
        "car",
        "motorcycle",
        "airplane",
        "bus",
        "train",
        "truck",
        "boat",
        "traffic light",
        "fire hydrant",
        "",
        "stop sign",
        "parking meter",
        "bench",
        "bird",
        "cat",
        "dog",
        "horse",
        "sheep",
        "cow",
        "elephant",
        "bear",
        "zebra",
        "giraffe",
        "",
        "backpack",
        "umbrella",
        "",
        "",
        "handbag",
        "tie",
        "suitcase",
        "frisbee",
        "skis",
        "snowboard",
        "sports ball",
        "kite",
        "baseball bat",
        "baseball glove",
        "skateboard",
        "surfboard",
        "tennis racket",
        "bottle",
        "",
        "wine glass",
        "cup",
        "fork",
        "knife",
        "spoon",
        "bowl",
        "banana",
        "apple",
        "sandwich",
        "orange",
        "broccoli",
        "carrot",
        "hot dog",
        "pizza",
        "donut",
        "cake",
        "chair",
        "couch",
        "potted plant",
        "bed",
        "",
        "dining table",
        "",
        "",
        "toilet",
        "",
        "tv",
        "laptop",
        "mouse",
        "remote",
        "keyboard",
        "cell phone",
        "microwave",
        "oven",
        "toaster",
        "sink",
        "refrigerator",
        "",
        "book",
        "clock",
        "vase",
        "scissors",
        "teddy bear",
        "hair drier",
        "toothbrush",
    ];
    L.get(idx).copied().filter(|s| !s.is_empty())
}
