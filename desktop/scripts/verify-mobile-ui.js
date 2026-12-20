const fs = require("fs");
const html = fs.readFileSync("peer/ui/v2/index.html", "utf8");
const must = [
  "get('surface') === 'mobile'",
  "mobileSurface",
  "html.mobile-surface",
  'x-show="!mobileSurface"',
  "dashboardTab: defaultTab",
  "sidebarCollapsed: mobileSurface ? true : false",
  "loadChatModels()",
  "chat-composer",
  "chatCompact",
  "chat.pane",
  "backToChatList()",
  "chat-compact-list",
  "chat-thread-pane",
  "viewport-fit=cover",
  "user-scalable=no",
  "safe-area-inset-top",
  "touch-action: manipulation",
  "completeSetupWithoutLocalModel",
  "/api/client/setup/complete",
  "Continue without a local model",
  // Camera vision (live detection, tap a box for OCR / AI)
  "/assets/camera.js",
  "cameraPanel()",
  "switchDashboardTab('camera')",
  "openRegion(d)",
];
const missing = must.filter((s) => !html.includes(s));
if (missing.length) {
  console.error("Missing mobile surface markers:", missing);
  process.exit(1);
}
console.log("mobile surface UI markers: OK (" + must.length + ")");

const camera = fs.readFileSync("peer/ui/v2/camera.js", "utf8");
const cameraMust = [
  "facingMode",
  "playsinline",
  "/api/client/vision/detect",
  "/api/client/vision/analyze",
  "'ocr_llm'",
  "'ocr'",
  "'llm'",
  "'ocr_text_llm'",
  "MAX_REMOTE_B64",
];
const cameraMissing = cameraMust.filter((s) => !(camera + html).includes(s));
if (cameraMissing.length) {
  console.error("Missing camera UI markers:", cameraMissing);
  process.exit(1);
}
console.log("camera UI markers: OK (" + cameraMust.length + ")");
