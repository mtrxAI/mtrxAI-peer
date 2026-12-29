# Where inference runs

Settings > **Where it runs** decides which places may process each kind of data, and which engines
this peer offers to others. Code: `peer/src/agent_harness/policy.rs`; stored in
`agent_harness.json` under `inference`.

| Data | This peer and paired devices | Private clusters and swarms | Public clusters | Cloud services |
| --- | --- | --- | --- | --- |
| Camera (detection, OCR, image questions) | always; paired devices can be turned off | off, opt-in + ticked networks | never | off, opt-in |
| Voice (STT, TTS) | always; paired devices can be turned off | off, opt-in + ticked networks | never | off, opt-in |
| Text (chat, agents, embeddings) | always | on | on | on |

- Peers and cloud are independent choices. Nothing widens silently: when the allowed places cannot
  serve a request, it fails and the error names the setting.
- A cluster counts as private only when its visibility is exactly `private`. A swarm has no
  visibility: it is as private as its token, so the user ticks each network (`trusted_networks`).
  Networks the peer left, or that became public, are dropped on the next save.
- **Cloud** means the URL is neither this computer nor the local network
  (`policy::endpoint_is_cloud`; Tailscale-style 100.64.0.0/10 is local). Your own server on a public
  address counts as cloud.
- A phone sends its limits with each call to the paired desktop, which applies the stricter of the
  two. Older desktops ignore them.
- Text of a voice message, once transcribed, is a normal chat message and follows the text row.

## My devices

"Use my devices" (`vision.use_paired_remotes`, `speech.use_paired_remotes`; on by default) lets camera
and voice requests go to paired computers. For the camera, "Analyze images on" picks one of them
(`vision.run_on_remote`, a `remote_id`): every detection, OCR and image question then runs there and
nowhere else, and fails with an error that names this setting when that computer cannot be reached.
**Automatic** (empty) tries this device first, then the paired ones. The Camera page has the same
choice. The chosen computer still applies the phone's limits to anything it would pass on.

Chat has no such option: it does not use the models of a paired computer directly.

## Offering engines

`inference.share`: `vision_detect`, `vision_ocr`, `speech_stt`, `speech_tts` and `networks`, all off by
default. Offered engines are announced in the ordinary model list as `mtrxai/vision-detect`,
`mtrxai/vision-ocr`, `mtrxai/speech-stt` and `mtrxai/speech-tts`, so lobby and gossip need no change;
0.7.0 peers keep them out of chat model lists, older peers show them as models that do not answer.
An engine backed by a cloud service is neither offered nor served. `speech.share_with_swarm` (voice
on every swarm) from earlier versions still works, with the same rule.

Hosted chat models (OpenAI and similar) are announced with `details.format: "hosted"`; peers use them
only where cloud is allowed. A peer older than 0.7.0 does not send this mark.

## Limits

- The peer that runs a task sees the image or the audio in clear. Transport is encrypted, but these
  tasks are not sealed to the provider's cell; with `MTRXAI_SEALED_INFERENCE=require` they are refused.
- Tasks are not metered: no credits, no Activity rows.

## Upgrading

Files without `inference` keep what was explicitly set up: a cloud STT/TTS or vision endpoint turns
that cloud permission on, and `speech.remote_peers` allows those swarms for voice. A cloud **chat
model** used for camera questions must be allowed again.

## Tests

`cargo test -p peer --lib agent_harness::policy` and `cargo test -p peer-tests --test network_tasks`
(the transports are replaced by channels).
