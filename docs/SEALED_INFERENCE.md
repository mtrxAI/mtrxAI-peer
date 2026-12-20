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
