# RECAP backend

An Axum server for the existing RECAP frontend. It binds to `127.0.0.1:8080` by default and exposes `/ws`, the meeting API, and `/health`. The frontend remains a separate static Vercel deployment.

## API keys and configuration

The existing project file `../.env` holds `SARVAM_API_KEY`. The backend reads it when the process environment and `backend/.env` do not supply a nonempty key. Both files are Git-ignored.

Sherpa-ONNX works locally with model files and requires no key. Live notes and Q&A use a hosted chat-completions endpoint. Set `LLM_API_KEY` in the backend environment, or leave it blank to reuse `SARVAM_API_KEY` when `LLM_URL` is an official Sarvam Chat Completions endpoint. Set `LLM_URL` and `LLM_MODEL` for your provider. The endpoint must accept bearer authentication and JSON-object responses. The example points to OpenAI; a Sarvam key must be used only with the appropriate Sarvam endpoint and model if you choose Sarvam for notes as well.

Copy `.env.example` to `.env` in this backend folder. Set `FRONTEND_ORIGIN` to the frontend's exact HTTPS origin. You can list multiple origins separated by commas. The first origin is used in share links. `DEV=1` adds the two loopback origins on port 8080.

Use `STORE=memory` for an ephemeral demo. For persistent meetings, set `STORE=firestore`, `FIREBASE_PROJECT_ID`, and `GOOGLE_APPLICATION_CREDENTIALS` to the path of a service account JSON file with Firestore access. Keep that file outside the Git repo. Apply `firestore.rules` and `firestore.indexes.json` to the Firebase project through your usual Firebase workflow. The rules deny direct client access; the backend uses the service account.

For private, account-owned recordings, set `FIREBASE_AUTH_API_KEY` on Render to the Firebase web app API key from the same project. Configure the Vercel frontend with the matching Firebase variables before testing. Render verifies Firebase ID tokens on owner routes and at the start of a WebSocket recording. Set `STORE=firestore` for durable history. Existing records without an owner ID remain separate from account history. Share links remain read-only and revocable.

The server builds tasks and conversation entities from the finalized transcript. Confirm tasks before exporting them. Jira Cloud and Azure DevOps exports use the destination token supplied for that specific request. Dubbing uses `SARVAM_API_KEY` for translation and speech synthesis.

## Deploy to Render

1. Push the backend source and the repository's `render.yaml` to GitHub. In the Render Dashboard, select **New → Blueprint** and connect the repository. Render builds the Docker image and downloads the Sherpa models during the build.
2. Enter `SARVAM_API_KEY` and `LLM_API_KEY` when prompted. The Blueprint uses Sarvam for both services. The same key works for both if it also has Chat Completions access.
3. Open `https://<service>.onrender.com/health` and confirm it returns `ready`. In Vercel's Production environment variables, set `RECAP_API_URL=https://<service>.onrender.com` and `RECAP_WS_URL=wss://<service>.onrender.com/ws`, then redeploy.
4. On the deployed frontend, record a short English meeting to test Sherpa and a short Hindi meeting to test Sarvam. Check CPU and memory in Render's Metrics tab during the English recording.

The Blueprint uses Render Free in Singapore for a live demo. The instance sleeps after inactivity and `STORE=memory` clears meeting history on restart. For persistent storage, set `STORE=firestore` and `FIREBASE_PROJECT_ID` on Render, upload the service account JSON as a Render secret file named `firestore.json`, and set `GOOGLE_APPLICATION_CREDENTIALS=/etc/secrets/firestore.json`.

## Run on your laptop

Prerequisites are a current stable Rust toolchain with Cargo, and `cloudflared` for the tunnel. The standard Cargo build of the native Sherpa bindings retrieves the matching native library if you have not supplied one through `SHERPA_ONNX_LIB_DIR`. The model download scripts retrieve the English Zipformer, multilingual Whisper, Silero VAD, and speaker embedding assets.

On macOS or Linux:

```bash
./scripts/download_models.sh
./scripts/run.sh
```

On Windows PowerShell:

```powershell
.\scripts\download_models.ps1
.\scripts\run.ps1
```

The launcher builds the backend, waits for `/health`, starts the Quick Tunnel, checks public health, and prints its two URLs. Use `RECAP_TUNNEL=0` in the environment for loopback only or when running a named tunnel separately. The launchers use the exported `BIND_ADDR` or the default port. If you set `TUNNEL_URL` for a named tunnel, have that tunnel running before the backend starts so the startup probe can reach it.

### Connect the existing frontend

In the Vercel project configuration, set `RECAP_API_URL` to the printed HTTPS origin and `RECAP_WS_URL` to the printed `wss://…/ws` URL. Then redeploy the frontend so its Rust/WASM build can read those values. No source edits are needed. Quick Tunnels change URL on each run. A named tunnel with a fixed host avoids repeated Vercel builds.

For a local backend test without providers, from the backend directory run:

```bash
STORE=memory cargo run --no-default-features -- --mock-stt
```

Or run `./scripts/run.sh --mock-stt` to expose the mock session to Vercel. Use the deployed frontend **without** `?mock=1` to exercise this backend with audio frames. The frontend's own `?mock=1` mode is an independent demo. On Windows the equivalent local command is `$env:STORE='memory'; cargo run --no-default-features -- --mock-stt`.

### Protocol details

- Contract WebSocket clients receive string `speaker` IDs, `utt_id`, and `start_ms`. The existing Leptos client identifies itself through its optional `session_id`; it receives its numeric `speaker` plus `speaker_id`, `id`, and `at_ms` compatibility fields. A named room or Leptos session can reattach for 45 seconds after disconnect. The server cannot recover audio bytes that the browser lost before they reached the socket.
- In a provider fallback, contract clients receive `error.code=provider_fallback` and the session continues. The existing Leptos client treats every error frame as terminal, so its connection continues through fallback without that frame. The server logs the provider transition.
- Sarvam receives 16 kHz PCM16 as base64 JSON over its realtime WebSocket. The current realtime API exposes segment timestamps. When it supplies no speaker label the backend uses `spk_0`. English diarization uses endpoint segments and speaker embeddings. With no embedding model it also uses `spk_0`.
- Meeting responses include both the contract's `utterances` and the frontend's `transcript` aliases. Shared responses omit the internal owner ID, provider, source, and share token. The public backend is for a controlled demo. Generated owner IDs serve as opaque access links, so keep them private and choose an unguessable ID if supplying your own. An origin allowlist limits browser access; it does not authenticate API callers. Use access controls before long-running or public use.
- Ask defaults to a JSON answer with numeric citations for the current frontend. Send `Accept: application/x-ndjson` to receive deltas and an `at_ms` citations event over a Quick Tunnel. `Accept: text/event-stream` serves the same stream as SSE on loopback or a named tunnel that supports SSE. Quick Tunnels do not support SSE. Both streams start after the hosted answer is validated.
- Finals are flushed in batches of at most 20 or every two seconds. Pending Firestore writes survive a socket or provider disconnect while the backend process stays alive. The memory store and any queued writes are ephemeral across process restarts.

### Demo-day checklist

1. Plug in power and disable sleep for the demo. Have a phone hotspot ready and test the exact network before presenting.
2. Verify real speech end to end. Try Hindi with Sarvam, English with streaming Sherpa, and `./scripts/run.sh --force-fallback` with Hindi to test the offline Whisper route.
3. Measure provider latency using a representative speech recording. Report the measured p50 and p95, especially on the demo network.

   ```bash
   cargo run --bin latency_test -- sarvam hi ./recording.wav
   cargo run --bin latency_test -- streaming en ./recording-en.wav
   cargo run --bin latency_test -- whisper hi ./recording.wav
   ```

   The tool sends audio in real time and prints per-partial lag plus p50 and p95. Provider partials that omit timestamps use the latest submitted audio end as the estimate.

4. Confirm `/health` on loopback and the tunnel, and check that Vercel points at the current tunnel. Record, pause, resume, stop, share, open the share URL, and revoke it.
5. Keep the frontend's `?mock=1` route ready as a last resort.

Run the backend protocol smoke test with `cargo test --no-default-features --test mock_contract`. This checks both wire formats, the sample clock across pause and resume, saved notes, and share revocation using the memory store.
