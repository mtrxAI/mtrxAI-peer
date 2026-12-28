# Camera vision (object detection, OCR, image questions)

The **Camera** tab (desktop and mobile app) shows the camera video with live object detection.
On phones the running camera covers the whole screen: actions float over the video and the button at the
top right opens a panel with the other options (fill or fit, minimum confidence, AI model).
Tap a box, or **Analyze frame** (**Analyze** on phones), to run one of four actions on that region:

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
   suitable chat model. With `vision.run_on_remote` the user picks one paired computer for
   everything: steps 1 and 3 are skipped.

3. If the user allows it for the camera (off by default): members of the **private** clusters and
   swarms they ticked that offer detection or OCR. Never public clusters. For `analyze`, OCR and
   the chat model may each run on a different place; `source` names them.

A cloud service (`vision.endpoint` or a hosted chat model) is a separate permission, also off by
default. See [WHERE_IT_RUNS.md](WHERE_IT_RUNS.md) for the settings and how they are enforced.

A request from a network member is served by this peer's own engines only (no re-forwarding, no
cloud) and only for `detect` and `ocr`; `analyze` is for paired devices. Frames are processed in
memory, never written to disk or logs by mtrxAI.

LLM steps call this peer's OpenAI-compatible proxy (`/v1/chat/completions`, `image_url` data
URLs), marked as camera data so the proxy applies the same limits; within them local backends,
inference cells and mesh models all work. A model counts as vision-capable
when the catalog says so (Ollama `capabilities: ["vision"]`, or `vision: true` on a custom model);
`/api/client/chat/models` now returns that flag. `vision.chat_model` / `vision.text_model` pin the
models; otherwise the first suitable one is used (local before remote).

## Built-in engines (feature `vision-onnx`, default on)

| Engine | Models (id) | Licence | Download |
| --- | --- | --- | --- |
| Detection | RF-DETR Nano int8 (`rfdetr-nano-int8`, default), Nano fp32, Small int8/fp32, Medium int8/fp32, Large fp32; D-FINE S and M | Apache-2.0 | 29–490 MB, `onnx-community/*-ONNX` |
| OCR | PP-OCRv5 mobile: English (`ppocrv5-mobile-en`, default), Latin languages (Italian, French, German, Spanish…), Chinese/English/Japanese, Cyrillic, Korean; PP-OCRv5 server Chinese/English/Japanese | Apache-2.0 | 13–175 MB, `PaddlePaddle/*_onnx` |
| Runtime | ONNX Runtime 1.29.0 CPU or CUDA 12; 1.24.4 DirectML | MIT | 10–420 MB, Microsoft GitHub release / NuGet |

int8 models are meant for the CPU; fp32 and the server OCR models for a GPU. All URLs are pinned
(commit or release) and checked against a SHA-256 in `vision/catalog.rs`. Files go to
`<data dir>/vision` (`vision.models_dir`). The runtime is loaded at run time (`ort` with
`load-dynamic`, nothing native at build time); `vision.ort_library` or `ORT_DYLIB_PATH` use an
existing library instead. Prebuilt runtimes exist for Linux x64/arm64, macOS arm64 and Windows
x64/arm64; elsewhere (Android, Intel Mac) the peer uses its paired remote unless a library is
configured. Downloads honour `SSL_CERT_FILE` for TLS-inspecting proxies.

Downloads run in the background: a camera request waits up to 45 s, then answers "still
downloading (n%)"; the status carries `progress` and the Settings page shows a progress bar.

## GPU acceleration (`vision.accelerator`)

| Choice | What it does |
| --- | --- |
| `auto` (default) | Windows: DirectML (any DirectX 12 GPU). Linux x64 with an NVIDIA driver: CUDA 12. macOS arm64: CoreML. Otherwise CPU. |
| `cpu` | CPU build only (smallest download). |
| `cuda` | CUDA 12 build (Linux x64, Windows x64). On Linux, if the system has no CUDA 12 / cuDNN 9 libraries, NVIDIA's redistributable wheels are downloaded from PyPI into `vision/cuda12` (about 1.5 GB, pinned SHA-256). Windows needs CUDA 12 and cuDNN 9 installed (or use DirectML). |
| `directml` | ONNX Runtime 1.24.4 DirectML build + `DirectML.dll` 1.15.4 from NuGet (about 215 MB). 1.24 is the last release with DirectML; RF-DETR int8 was checked on it. |
| `coreml` | CoreML provider of the normal macOS build (GPU and Neural Engine), compiled models cached in `vision/coreml-cache`. |
| `rocm`, `migraphx`, `openvino` | Need `vision.ort_library` pointing at an ONNX Runtime built with that provider. With a custom library, `auto` tries every provider it offers. |

`vision.gpu_device` picks the GPU index. Every session tries the planned provider and falls back
to the CPU if it cannot start (no GPU, no driver, missing libraries); the status lists why under
`accelerator.notes` and each engine reports its `device` (also in the `source` of detect/OCR
responses, e.g. `local, NVIDIA CUDA`). Only one ONNX Runtime can be loaded per process, so
switching between builds (e.g. CPU → CUDA) needs a restart (`accelerator.restart_required`).

## Custom models

Settings → Camera → **Import a model**, or `PUT /api/client/vision/uploads` (raw file body, up to
2 GB, returns `upload_id`) followed by `POST /api/client/vision/models`:

```json
{"kind": "detect", "name": "Site safety", "model": {"upload_id": "…"}, "labels_text": "helmet\nvest"}
{"kind": "detect", "name": "My D-FINE", "model": {"url": "https://huggingface.co/…/model.onnx", "sha256": "…"}}
{"kind": "ocr", "name": "Greek", "model": {"upload_id": "…"}, "dict_text": "<inference.yml or one char per line>", "det": {"upload_id": "…"}}
```

- Detection: DETR family (`logits`/`pred_boxes` or RF-DETR's `dets`/`labels`) or YOLO-style heads
  (`[1, 4+C, N]`, transposed, or with an objectness column; letterboxed input, NMS). Format, input
  size and class names are read from the model (output shapes, Ultralytics `names`/`imgsz`
  metadata); 80/91-class models default to COCO names. Overrides: `format`, `input`,
  `preprocess` (`unit` or `imagenet`), `labels`.
- OCR: a PaddleOCR recognizer (height 48, CTC) plus its dictionary; the class count must match.
  The built-in PP-OCRv5 mobile text detector is used unless `det` is given.
- The model is loaded with ONNX Runtime before it is accepted; failures leave nothing behind.
  Imports live in `vision/custom/<id>/` (`model.json` + files) and appear in the model lists.
- `DELETE /api/client/vision/models/<id>` removes an import (not while selected), or frees the
  disk space of a downloaded built-in model (it is downloaded again when used).

Licences of imported models are the user's responsibility (YOLO weights from Ultralytics are
AGPL); the built-in catalog stays permissive.

Detection (DETR): plain resize to the model size, ImageNet (RF-DETR) or 0–1 (D-FINE) scaling, sigmoid scores; queries whose
best class is "no object" are dropped, light per-class NMS. OCR: DB text map → connected regions
(axis-aligned, unclip 1.5) → crops at height 48 → greedy CTC with the model's dictionary. Text
must be roughly level; strongly rotated text is a known limit.

## Live mode and limits

The app sends one frame at a time (640 px JPEG for detection, at most one request in flight) and
paces itself on the measured latency. Taps send the region at up to 1280 px. Limits: 2 MB base64
per local request, 700 KB per request forwarded to another peer (the device link carries one JSON
message of at most 1 MiB).

## Configuration (`agent_harness.json` → `vision`)

`enabled`, `auto_download`, `models_dir`, `ort_library`, `accelerator` (`auto`), `gpu_device` (0),
`detect_model`, `ocr_model`,
`score_threshold` (0.5), `threads` (0 = runtime default), `endpoint {url, api_key}`, `chat_model`,
`text_model`, `use_paired_remotes`. Editable in Camera → Settings (local only). **Download and
load engines** pre-fetches everything; otherwise it happens on the first request.

## API

- `GET /api/client/vision/status`
- `POST /api/client/vision/prepare` (local only)
- `PUT /api/client/vision/uploads`, `POST /api/client/vision/models`, `DELETE /api/client/vision/models/<id>` (local only)
- `POST /api/client/vision/detect` `{image_b64, mime?, score_threshold?, max_detections?, classes?}`
- `POST /api/client/vision/ocr` `{image_b64, mime?}`
- `POST /api/client/vision/analyze` `{image_b64, mime?, mode, prompt?, label?, model?}`

Boxes and polygons are normalized to 0..1 of the image sent.

## Tests

- Unit: `cargo test -p peer --lib vision` (pre/post-processing, CTC, prompts, model choice).
- Real models: `MTRXAI_VISION_TEST_DIR=<dir> [MTRXAI_VISION_TEST_DOWNLOAD=1] cargo test -p peer --lib vision::engine`
  (reads the committed sample card exactly; with `MTRXAI_VISION_TEST_DOWNLOAD=1` it also checks
  the pinned downloads and checksums).
- Model management: `cargo test -p peer-tests --test vision_models` (catalog, accelerator
  validation, uploads, failed imports, deletes; with `MTRXAI_VISION_TEST_DIR` also real imports of a
  D-FINE and an OCR recognizer, and with `MTRXAI_VISION_TEST_YOLO` a YOLO head with metadata).
  `MTRXAI_VISION_TEST_DETECT`, `_OCR` and `_ACCEL` select models and accelerator for the
  `vision::engine` tests.
- End to end: `cargo test -p peer-tests --test vision` — a phone process with no engines sends
  frames to the desktop over the device link; detection, OCR and all four analyze modes, with a
  mock vision endpoint and mock LLM, or the real engines when `MTRXAI_VISION_TEST_DIR` is set.
- UI markers: `node desktop/scripts/verify-mobile-ui.js`.

## Later

- Evaluate moving the detection/OCR engines into **icell** (isolation, sealing like swarm LLM
  inference).
- Sealing detection and OCR for the provider's cell, as for swarm LLM inference: today the owner of
  the peer that runs them could read the images.
- Rotated text (min-area boxes).
- Built-in speech-to-text (Whisper via ONNX Runtime) reusing the same runtime and accelerator;
  today speech uses OpenAI-compatible servers (`docs/AGENT_HARNESS.md`).
