# Camera vision (object detection, OCR, image questions)

The **Camera** tab (desktop and mobile app) shows the camera video with live object detection.
Tap a box, or **Analyze frame**, to run one of four actions on that region:

| Action | What runs | Needs |
| --- | --- | --- |
| Read + ask AI (`ocr_llm`, default) | OCR, then a vision LLM gets the image and the recognized text | OCR engine + a model that accepts images |
| Read text (`ocr`) | OCR only | OCR engine |
| Ask AI (`llm`) | A vision LLM looks at the image | a model that accepts images |
| Read, ask AI (text) (`ocr_text_llm`) | OCR, then any chat model gets only the text | OCR engine + any chat model |

An optional question and model can be given; results can be copied or read aloud (speech TTS,
browser fallback). Code: `peer/src/agent_harness/vision/`, UI `peer/ui/v2/camera.js`, wire types
`mtrxai_protocol::vision` (mtrxAI-common).

## Where inference runs

Never in the page. Each request goes to the peer's own API, which resolves it like speech:

1. `vision.endpoint` (an external server with the same `/detect` and `/ocr` JSON contract), else
   the built-in ONNX engines when this peer can run them.
2. Otherwise the **paired remotes** over the device link (`use_paired_remotes`, default on): the
   phone uses the desktop. `analyze` is forwarded whole when this peer lacks the OCR engine or a
   suitable chat model.

A request that came from another peer is served locally only (no re-forwarding). Vision routes
are allowed on the device link for paired devices only; they are **not** reachable over swarms.
Frames are processed in memory, never written to disk or logs.

LLM steps call this peer's OpenAI-compatible proxy (`/v1/chat/completions`, `image_url` data
URLs), so local backends, inference cells and mesh models all work. A model counts as vision-capable
when the catalog says so (Ollama `capabilities: ["vision"]`, or `vision: true` on a custom model);
`/api/client/chat/models` now returns that flag. `vision.chat_model` / `vision.text_model` pin the
models; otherwise the first suitable one is used (local before remote).

## Built-in engines (feature `vision-onnx`, default on)

| Engine | Model | Licence | Download |
| --- | --- | --- | --- |
| Detection | RF-DETR Nano int8 (`rfdetr-nano-int8`, 384 px), also Nano fp32 and Small int8 | Apache-2.0 | ~29 MB, `onnx-community/rfdetr_*-ONNX` |
| OCR | PP-OCRv5 mobile det + English rec (`ppocrv5-mobile-en`) | Apache-2.0 | ~13 MB, `PaddlePaddle/*_onnx` |
| Runtime | ONNX Runtime 1.29.0 (CPU) | MIT | 8–70 MB, Microsoft GitHub release |

All URLs are pinned (commit or release) and checked against a SHA-256 in
`vision/catalog.rs`. Files go to `<data dir>/vision` (`vision.models_dir`). The runtime is loaded
at run time (`ort` with `load-dynamic`, nothing native at build time); `vision.ort_library` or
`ORT_DYLIB_PATH` use an existing library instead. Prebuilt runtimes exist for Linux x64/arm64,
macOS arm64 and Windows x64/arm64; elsewhere (Android, Intel Mac) the peer uses its paired remote
unless a library is configured. Downloads honour `SSL_CERT_FILE` for TLS-inspecting proxies.

Detection: plain resize to the model size, ImageNet normalization, sigmoid scores; queries whose
best class is "no object" are dropped, light per-class NMS. OCR: DB text map → connected regions
(axis-aligned, unclip 1.5) → crops at height 48 → greedy CTC with the model's dictionary. Text
must be roughly level; strongly rotated text is a known limit.

## Live mode and limits

The app sends one frame at a time (640 px JPEG for detection, at most one request in flight) and
paces itself on the measured latency. Taps send the region at up to 1280 px. Limits: 2 MB base64
per local request, 700 KB per request forwarded to a paired peer (the device link carries one JSON
message of at most 1 MiB).

## Configuration (`agent_harness.json` → `vision`)

`enabled`, `auto_download`, `models_dir`, `ort_library`, `detect_model`, `ocr_model`,
`score_threshold` (0.5), `threads` (0 = runtime default), `endpoint {url, api_key}`, `chat_model`,
`text_model`, `use_paired_remotes`. Editable in Camera → Settings (local only). **Download and
load engines** pre-fetches everything; otherwise it happens on the first request.

## API

- `GET /api/client/vision/status`
- `POST /api/client/vision/prepare` (local only)
- `POST /api/client/vision/detect` `{image_b64, mime?, score_threshold?, max_detections?, classes?}`
- `POST /api/client/vision/ocr` `{image_b64, mime?}`
- `POST /api/client/vision/analyze` `{image_b64, mime?, mode, prompt?, label?, model?}`

Boxes and polygons are normalized to 0..1 of the image sent.

## Tests

- Unit: `cargo test -p peer --lib vision` (pre/post-processing, CTC, prompts, model choice).
- Real models: `MTRXAI_VISION_TEST_DIR=<dir> [MTRXAI_VISION_TEST_DOWNLOAD=1] cargo test -p peer --lib vision::engine`
  (reads the committed sample card exactly; with `MTRXAI_VISION_TEST_DOWNLOAD=1` it also checks
  the pinned downloads and checksums).
- End to end: `cargo test -p peer-tests --test vision` — a phone process with no engines sends
  frames to the desktop over the device link; detection, OCR and all four analyze modes, with a
  mock vision endpoint and mock LLM, or the real engines when `MTRXAI_VISION_TEST_DIR` is set.
- UI markers: `node desktop/scripts/verify-mobile-ui.js`.

## Later

- Evaluate moving the detection/OCR engines into **icell** (isolation, sealing like swarm LLM
  inference).
- Swarm sharing (opt-in, sealed icells only) and capability advertisement (`vision.detect`,
  `vision.ocr` in `mtrxai_protocol::vision`).
- Rotated text (min-area boxes), more OCR languages.
