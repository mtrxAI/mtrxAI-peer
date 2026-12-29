# Sealed inference

Goal: the peer that hosts the LLM (the provider) must not be able to read conversations it
serves. The provider's peer process, and anyone with access to it, only ever handles ciphertext.

```
consumer peer ──(swarm proxy, optional room E2EE)──▶ provider peer ──TLS──▶ icell ──▶ llama.cpp
   seals to the cell key                              relays envelope       opens, runs,
   opens the response                                 relays sealed bytes   seals response
```

## How it works

1. **Advertise.** The provider reads `/mtrxai/v1/info` from its first attached inference cell
   (llama.cpp engine) and publishes `cell_e2ee` (public key, key id, optional attestation
   evidence):
   - **swarms**: in its catalog (`CatalogSync` / `CatalogUpdate`);
   - **clusters**: in `RespondConnectOffer.cell_e2ee` when it accepts a connection; the lobby
     relays it unchanged in the approved `ConnectUpdate.provider_cell_e2ee`.
2. **Seal.** When the consumer routes a request to that provider (swarm `send_outbound_proxy`,
   cluster `connect_and_proxy`), it checks the key and
   evidence, enforces the pin (below) and encrypts the request with
   [`mtrxai-sealed-v1`](../../mtrxAI-common/mtrxai-sealed) (X25519 + HKDF-SHA256 +
   ChaCha20-Poly1305). Ollama `/api/chat` is mapped to `/v1/chat/completions` inside the
   envelope; the body is padded to a 1 KiB multiple. The provider receives only
   `{"model", "stream", "mtrxai_sealed": <envelope>}`.
3. **Relay.** The provider POSTs the envelope to the cell's `/mtrxai/v1/sealed` and streams the
   sealed response back as `{"mtrxai_sealed_chunk": "<base64>"}` lines. Afterwards it reads
   token counts (never content) from `/mtrxai/v1/sealed/usage/{id}` and appends one
   `{"mtrxai_sealed_usage": true, "usage": {...}}` line for credits.
4. **Open.** The consumer authenticates every frame (counter nonces, explicit final frame),
   rejects plaintext injected by the provider and truncated streams, and translates the
   OpenAI stream back to Ollama NDJSON when the client used `/api/chat`.

## Running a cell from the dashboard

LLM servers, "Run icell" downloads `mtrxai/mtrx-icell` (`:cuda` when there is an NVIDIA GPU and you
want to use it), starts it with Docker, Podman or nerdctl and attaches it as a server. The default
runtime is in Settings, General, "Container runtime"; when more than one is available the dialog
lets you pick another. The peer runs one cell at a time.

The container has the restrictions of the compose file in `mtrxAI-icell/docker`: read-only, no
capabilities beyond those needed to hand `/models` to the cell's user, and a port on loopback only
(8443, or the next free one). The peer makes its admin and inference tokens and keeps them with the
server's other secrets. It starts again with the container runtime until you stop it. Removing the
server deletes the container but not the models, which stay in the `mtrxai-icell-models` volume of
that runtime.

- `MTRXAI_ICELL_IMAGE` runs another image, for example one built locally.
- The cell makes its own certificate, so "Accept self-signed TLS on LLM servers" must be on (it is by default).
- It runs without hardware evidence (`CELL_ATTESTATION=none`). For TPM or TEE attestation use the compose file.
- API: `GET /api/client/containers`, `GET`/`POST /api/client/llm/cell`, `POST /api/client/llm/cell/{start,stop}`.

## Policy (`MTRXAI_SEALED_INFERENCE`, consumer side)

| Value | Behaviour |
|-------|-----------|
| `auto` (default) | Seal whenever the provider advertises a cell key; otherwise send as before. |
| `require` | Refuse providers that do not advertise a cell key. |
| `attested` | Also require TPM evidence that verifies against the key. |
| `off` | Never seal. |

## Evidence and pinning

If the cell publishes TPM evidence (`CELL_ATTESTATION=tpm`), the consumer verifies the quote
signature and that it commits to the advertised key, then pins the TPM attestation key
fingerprint and the PCR digest for that provider on first use
(`sealed_cell_pins.json` next to the peer config, or `MTRXAI_SEALED_PINS_PATH`). Later requests
are refused when the TPM identity or the measured-boot state changes, or when a provider that
had evidence stops presenting it. Confidential-VM evidence (`CELL_ATTESTATION=tsm`) is checked
for key binding and pinned by provider name; verifying the vendor signature chain is planned in
the lobby (phase 2).

Where attested icells are required, the TPM must also be certified by its manufacturer and
registered on the lobby, see [Genuine TPMs](ATTESTATION.md#genuine-tpms).

## Fresh challenges and quarantine

A check that runs inside a cell cannot be trusted once the cell is modified, so the consumer decides. When a provider's cell advertises `attest_path`, the consumer first sends a random nonce through the provider (`{"mtrxai_attest": {nonce, key_id}}`, relayed to the cell's `POST /mtrxai/v1/attest`) and only sends the prompt after the answer verifies. The check is repeated after `MTRXAI_CELL_ATTEST_TTL_SECS` (default 300 s), in swarms and in clusters.

The answer is a TPM quote over the boot PCRs plus IMA PCR 10, bound to the nonce and the sealed key, with the host's IMA log. The consumer checks:

- the signature, the nonce and the key binding;
- the pinned TPM identity and boot digest;
- that the IMA log replays to the signed PCR 10;
- the measured `mtrxai-icell` and `llama-server` digests: pinned on first use, or limited to `MTRXAI_CELL_ALLOWED_DIGESTS` (comma-separated SHA-256);
- that no process-inspection tool ran on the host (gdb, strace, perf, …; extend with `MTRXAI_CELL_DENIED_EXECUTABLES`).

**Official builds.** Every icell release registers the SHA-256 of `mtrxai-icell` and `llama-server` of each image (version, CPU/CUDA, architecture) with the lobby; peers fetch the list from `GET /api/public/cell-builds` every 5 minutes. Once the list is not empty, a measured executable that is not in it (and not in `MTRXAI_CELL_ALLOWED_DIGESTS`) is refused as not original, and a digest that differs from the first-use pin but is an official release is accepted as an update and pinned. Admins revoke a release, or add their own build, in Admin → Builds. Before the first registered release, peers fall back to first-use pins.

Evidence that fails these checks puts the provider in **quarantine** (`sealed_cell_quarantine.json` next to the peer config, or `MTRXAI_CELL_QUARANTINE_PATH`): no request is sent to it and swarm routing skips it until the entry is removed. A legitimate icell upgrade also changes the digest: add the new digest to `MTRXAI_CELL_ALLOWED_DIGESTS` or remove the provider's pin.

A cell that does not answer (old provider peer, no TPM access) is not quarantined: with `attested` the request fails, with `auto`/`require` it is sent with a warning. `attested` also requires the IMA log (`MTRXAI_CELL_REQUIRE_IMA`, default on for `attested`).

## Blocking a tampered cell for the whole network

The provider signs every attestation answer it relays with its own peer key (`{"mtrxai_attest_answer": {provider_peer_id, answer_b64, signature}}`). When the answer proves tampering, the consumer quarantines the provider and sends the signed answer to the lobby (`POST /api/peers/cell-tamper-reports`). The lobby does not take the reporter's word:

- a report without the provider's signature is refused, so a peer cannot accuse another with made-up evidence;
- the lobby checks the TPM evidence itself. Forged or replayed evidence, evidence bound to another key, an IMA log that does not match the quote, a denied tool that ran on the host, or a digest outside the lobby's `MTRXAI_CELL_ALLOWED_DIGESTS` blocks the provider at once;
- anything it cannot confirm by itself (for example a digest that only differs from the reporter's first-use pin) waits for an admin on the **Security** page of the admin console.

A blocked peer is disconnected from every lobby and refused in both directions: it can neither send requests nor serve them, in clusters and swarms. Peers learn about blocks from the lobby at once (`PeerBanned` with reason `cell_tampered`) and also poll `GET /api/public/peers/blocked` every 5 minutes; they store them as `system` blocks and leave blocks the user set by hand alone. Admins get an email (`MTRXAI_ADMIN_ALERT_EMAILS` on the server). When an admin unblocks the peer (after the host reinstalled the official image), peers lift the block and challenge the cell again before using it.

Older providers relay the answer unsigned: the consumer still quarantines them, but cannot report them.

## Limits (be explicit with users)

- Without attestation, a malicious provider can advertise its own key instead of the cell's.
  Sealing then protects against passive logging, not an active operator. Use `attested`.
- A TPM quote proves which machine and boot state hold the cell, not that the host's root user
  cannot read process memory. Only a confidential VM (TDX / SEV-SNP) isolates memory from the
  host; icell's guard (no ptrace, no exec, key wiped on intrusion) raises the bar otherwise.
- Both swarm and cluster (WebRTC) routing are covered. In clusters the cell key reaches the
  consumer through the lobby, which only relays it (same trust as the swarm catalog: the claim
  comes from the provider; evidence and pins are what make it trustworthy).
- The provider still sees the model name, timing, sizes (padded) and token counts.
