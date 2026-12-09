# RECAP

RECAP is a single-page Leptos app with a three.js robot, a live recorder, and meeting notes.

## Preview on Vercel

1. Push this folder to a Git repository, keeping `vercel.json` at the project root.
2. Import the repository in Vercel. If the project is nested, set **Root Directory** to this folder. The checked-in configuration selects the **Other** framework preset, the build command, and the `dist` output directory.
3. After deployment, open `/?mock=1#recorder` in Chrome or Edge. Start recording to replay a fictional two-person meeting. Try the speaker names, pause, and **H** for highlights. Stop to generate notes and try the share link.
4. Open `/m/demo` for sample notes. Reload the generated `/s/…` URL to test Vercel’s deep-link rewrite.

The Vercel build installs Rust 1.100.1, the WebAssembly target, and Trunk 0.21.14 in the build environment. The project embeds the Latin subsets of IBM Plex Mono and Schibsted Grotesk and includes their licenses in the deployed output. The robot loads three.js 0.160.0 from unpkg. The app remains usable if the robot cannot load.

The demo requires no service or browser permission. It uses browser storage for the owner’s notes and edits. Opening a demo share URL in another browser displays the canonical sample meeting. Demo share revocation only affects this browser.

## Live service integration

Set these Vercel build environment variables and redeploy to connect a service.

| Variable | Value |
| --- | --- |
| `RECAP_WS_URL` | Full `wss://` endpoint for the transcription session |
| `RECAP_API_URL` | Optional REST origin. Leave unset to use same-origin `/api/…` endpoints |
| `RECAP_FIREBASE_API_KEY` | Firebase web app API key for accounts |
| `RECAP_FIREBASE_AUTH_DOMAIN` | Firebase web app auth domain |
| `RECAP_FIREBASE_PROJECT_ID` | Firebase project ID |
| `RECAP_GOOGLE_SIGN_IN` | Set to `1` after enabling Google in Firebase Authentication |

The service handles authentication, speech recognition, note generation, persistence, and cross-device share revocation. On a separate origin, allow the deployed site’s origin for credentialed REST requests and validate the browser’s WebSocket Origin.

### Accounts and meeting memory

Create a Firebase web app for RECAP and enable Email/Password in Authentication. Google sign-in is optional and requires configuring an OAuth support email in Firebase. Add the production frontend domain and the exact preview domains you plan to test to the authorized domains list. Set the three Firebase build variables above in Vercel, and configure the same project on Render before enabling accounts for users. The backend setup is documented in [backend/README.md](backend/README.md).

The public intro leads to the Account screen for sign-in and sign-up. After signing in, open `/dashboard` for the recorder, presence alerts, past transcripts, action items, and conversation memory. The dashboard reads signed-in history from Render. Conversation memory connects saved meetings, speakers, tasks, decisions, deadlines, projects, problems, and ideas. Each node has links back to the supporting meeting or timestamp. Browser-only meetings from older builds have no verified owner and are not imported automatically. The fictional recorder remains available at `/demo`.

Review the owner and deadline on an action card before confirming it. For direct export, choose a confirmed task and provide your Jira Cloud or Azure DevOps destination. The tracker token is used for that request. The optional tracker assignee field uses the tracker’s own account identifier. The agreed owner and deadline are included in the task description.

Meeting presence and alert sounds are controlled in the recorder. Alerts are based on final transcript lines and run while the browser can process the meeting. Mentions are silent, direct questions can play a sound, and urgent alerts can repeat if enabled. Choose a built-in sound or upload your own.

Dub the meeting translates the saved transcript and generates a downloadable WAV narration using Sarvam. It needs a server key with translation and text-to-speech access. The narration follows transcript order and uses a synthetic voice.

### WebSocket

- RECAP starts with `{"type":"start","lang":"auto","source":"mic","session_id":"…","resume_bytes":0}`. A tab uses `"source":"tab"`. When accounts are enabled, the start frame includes a Firebase `id_token`. A reconnect repeats the start with the same session ID and the number of bytes sent so far, then drains queued audio.
- Binary messages contain little-endian mono PCM16 at 16 kHz, in 100 ms frames. The final frame can be shorter.
- Other client messages are `{"type":"pause","paused":true}`, `{"type":"pause","paused":false}`, `{"type":"highlight","at_ms":7440}`, and `{"type":"stop"}`.
- Transcript frames have `type` (`partial` or `final`), a stable string `id`, a zero-based numeric `speaker`, `text`, and `at_ms`. They can include `end_ms` and `lag_ms`. A final replaces the corresponding partial.
- Finish with a `notes` frame containing `summary`, `decisions: [{text, at_ms}]`, and `actions: [{task, owner, due, at_ms}]`. Use the persisted meeting’s `meeting_id` if the service assigns its own ID. Optional fields include `title` and `language`.
- A terminal error is `{"type":"error","message":"…"}`. The audio backup uses the browser's recording format. Microphone input uses standard browser capture APIs. For meeting tab input, use a desktop browser that supports sharing tab audio, such as Chrome or Edge.

### REST

- `GET /api/meetings/:id` and `GET /api/shared/:token` return a meeting with `id`, `title`, a `notes` object, `date`, `duration_ms`, `language`, `transcript`, and a `speakers` map keyed by speaker index.
- `POST /api/meetings/:id/share` accepts the current meeting snapshot and returns `{"token":"…"}`. `DELETE /api/meetings/:id/share` revokes its link and returns a 2xx status.
- `POST /api/meetings/:id/ask` accepts `{"question":"…"}` and returns `{"answer":"…","citations":[7440]}`.

The Jira / Azure DevOps dialog sends `{"title":"…","actions":[…]}` to an HTTPS webhook supplied by the user. The webhook must accept JSON and allow the deployed site as a browser origin.
