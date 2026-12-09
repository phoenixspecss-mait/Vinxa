use crate::{
    models::{self, Client, Highlight, Lang, Meeting, Source, Speaker, Status, Utterance},
    router::App,
    store::{self, Write},
    stt::{EngineEvent, SttEvent},
};
use anyhow::{anyhow, Context, Result};
use axum::{
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Query, State},
    http::{header::ORIGIN, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap}, sync::{atomic::{AtomicBool, Ordering}, Arc}, time::Duration};
use tokio::{sync::{mpsc, Mutex, OwnedSemaphorePermit, Semaphore}, time::{self, Instant}};
use uuid::Uuid;

#[derive(Default, Deserialize)]
pub struct Options {
    meeting: Option<String>,
}

#[derive(Clone)]
struct Peer {
    id: Uuid,
    compat: bool,
    tx: mpsc::UnboundedSender<Value>,
}

#[derive(Clone)]
struct Handle {
    tx: mpsc::Sender<Command>,
    done: Arc<AtomicBool>,
}

pub struct Rooms {
    members: Mutex<HashMap<(Option<String>, String), Handle>>,
    capacity: Arc<Semaphore>,
}

impl Default for Rooms {
    fn default() -> Self {
        Self { members: Mutex::new(HashMap::new()), capacity: Arc::new(Semaphore::new(16)) }
    }
}

enum Command {
    Attach(Peer, u64),
    Detach(Uuid),
    Audio(Uuid, Vec<i16>),
    Pause(Uuid, bool),
    Highlight(Uuid, u64),
    Stop(Uuid),
    Notes(Result<models::Notes>),
}

pub async fn upgrade(State(app): State<App>, Query(query): Query<Options>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if headers.get(ORIGIN).is_some_and(|origin| !app.origins.contains(origin)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if query.meeting.as_deref().is_some_and(|id| !models::valid_id(id)) {
        return (StatusCode::BAD_REQUEST, "Invalid meeting ID").into_response();
    }
    if app.auth.is_some() && query.meeting.is_some() {
        return (StatusCode::BAD_REQUEST, "Use the signed-in session ID to reconnect").into_response();
    }
    ws.max_message_size(16 * 1024).max_frame_size(16 * 1024)
        .on_upgrade(move |socket| connection(socket, app, query.meeting))
}

fn error(code: &str, message: &str) -> Value {
    json!({ "type": "error", "code": code, "message": message })
}

async fn connection(socket: WebSocket, app: App, requested: Option<String>) {
    let (mut sink, mut source) = socket.split();
    let (sender, mut messages) = mpsc::unbounded_channel::<Value>();
    let mut heartbeat = time::interval(Duration::from_secs(15));
    heartbeat.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut pong = Instant::now();
    let client_id = Uuid::new_v4();
    let mut handle: Option<Handle> = None;
    let mut first = true;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if pong.elapsed() >= Duration::from_secs(45) { break; }
                if !matches!(time::timeout(Duration::from_secs(5), sink.send(Message::Ping(Vec::new().into()))).await, Ok(Ok(()))) { break; }
            }
            outgoing = messages.recv() => {
                let Some(value) = outgoing else { break };
                if !matches!(time::timeout(Duration::from_secs(5), sink.send(Message::Text(value.to_string().into()))).await, Ok(Ok(()))) { break; }
            }
            incoming = source.next() => {
                match incoming {
                    Some(Ok(Message::Pong(_))) => pong = Instant::now(),
                    Some(Ok(Message::Ping(_))) => {
                        if !matches!(time::timeout(Duration::from_secs(5), sink.flush()).await, Ok(Ok(()))) { break; }
                    }
                    Some(Ok(Message::Text(text))) => match serde_json::from_str::<Client>(&text) {
                        Ok(Client::Start { lang, source, session_id, resume_bytes, id_token }) => {
                            if handle.as_ref().is_some_and(|room| !room.done.load(Ordering::Acquire)) {
                                let _ = sender.send(error("meeting_active", "Stop this meeting before starting another one."));
                                continue;
                            }
                            let owner = if let Some(auth) = &app.auth {
                                let uid = match id_token {
                                    Some(token) => auth.verify(&token).await,
                                    None => None,
                                };
                                let Some(uid) = uid else {
                                    let _ = sender.send(error("sign_in_required", "Sign in again before recording."));
                                    continue;
                                };
                                Some(uid)
                            } else { None };
                            let peer = Peer { id: client_id, compat: session_id.is_some(), tx: sender.clone() };
                            let requested = first.then(|| requested.clone()).flatten();
                            let key = if first { session_id } else { None };
                            first = false;
                            match app.rooms.open(&app, requested, key, lang, source, owner).await {
                                Ok(room) => {
                                    if let Some(old) = handle.replace(room.clone()) {
                                        let _ = old.tx.try_send(Command::Detach(client_id));
                                    }
                                    if room.tx.send(Command::Attach(peer, resume_bytes)).await.is_err() { break; }
                                }
                                Err(error_value) => {
                                    tracing::debug!(%error_value, "Could not start meeting");
                                    let _ = sender.send(error("start_failed", "Could not start this meeting. Check the server log."));
                                }
                            }
                        }
                        Ok(control) => {
                            let Some(room) = &handle else {
                                let _ = sender.send(error("start_required", "Start a meeting before sending controls."));
                                continue;
                            };
                            let command = match control {
                                Client::Pause { paused } => Command::Pause(client_id, paused.unwrap_or(true)),
                                Client::Stop => Command::Stop(client_id),
                                Client::Highlight { at_ms } => Command::Highlight(client_id, at_ms),
                                Client::Start { .. } => unreachable!(),
                            };
                            if room.tx.send(command).await.is_err() { break; }
                        }
                        Err(_) => { let _ = sender.send(error("invalid_control", "The recording command is invalid.")); }
                    },
                    Some(Ok(Message::Binary(bytes))) => {
                        let Some(room) = &handle else {
                            let _ = sender.send(error("start_required", "Start a meeting before sending audio."));
                            continue;
                        };
                        if bytes.is_empty() || bytes.len() % 2 != 0 || bytes.len() > 3200 {
                            let _ = sender.send(error("invalid_audio", "Send mono PCM16 as frames up to 100 ms."));
                            continue;
                        }
                        let samples = bytes.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect();
                        if room.tx.send(Command::Audio(client_id, samples)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                }
            }
        }
    }
    if let Some(room) = handle { let _ = room.tx.send(Command::Detach(client_id)).await; }
}

impl Rooms {
    async fn open(&self, app: &App, requested: Option<String>, client_key: Option<String>, lang: Lang, source: Source, owner: Option<String>) -> Result<Handle> {
        if client_key.as_ref().is_some_and(|value| !models::valid_id(value)) {
            return Err(anyhow!("Invalid reconnect ID"));
        }
        let key = match (&requested, &client_key) {
            (Some(id), _) => format!("meeting:{id}"),
            (_, Some(id)) => format!("client:{id}"),
            _ => models::id(),
        };
        let key = (owner.clone(), key);
        let permit;
        let handle;
        let receiver;
        {
            let mut members = self.members.lock().await;
            if let Some(handle) = members.get(&key).filter(|entry| !entry.tx.is_closed()) {
                return Ok(handle.clone());
            }
            permit = self.capacity.clone().try_acquire_owned().context("All meeting sessions are occupied")?;
            if let Some(id) = &requested {
                if app.store.info(id).await?.is_some() {
                    return Err(anyhow!("Meeting ID is already in use"));
                }
            }
            let (tx, rx) = mpsc::channel(400);
            handle = Handle { tx, done: Arc::new(AtomicBool::new(false)) };
            receiver = rx;
            members.insert(key.clone(), handle.clone());
        }
        let room = Room::new(app, requested.unwrap_or_else(models::id), lang, source, owner);
        let app = app.clone();
        let identity = handle.clone();
        tokio::spawn(async move {
            room.run(receiver, app.clone(), identity.clone(), permit).await;
            let mut members = app.rooms.members.lock().await;
            if members.get(&key).is_some_and(|stored| stored.tx.same_channel(&identity.tx)) {
                members.remove(&key);
            }
        });
        Ok(handle)
    }
}

struct Room {
    meeting: Meeting,
    sample_clock: u64,
    finished_audio: bool,
    paused: bool,
    peer: Option<Peer>,
    disconnected_at: Option<Instant>,
    engine: crate::stt::Engine,
    engine_open: bool,
    sink: mpsc::UnboundedSender<Write>,
    pending: Vec<Utterance>,
    transcript: Vec<Utterance>,
    highlights: Vec<Highlight>,
    keys: HashMap<(u64, String), String>,
    unfinished: HashMap<String, (u64, Utterance)>,
    languages: BTreeMap<String, u64>,
    stop: Option<bool>,
    generating: bool,
    final_payload: Option<Value>,
}

impl Room {
    fn new(app: &App, id: String, lang: Lang, source: Source, owner: Option<String>) -> Self {
        let sink = store::writer(app.store.clone(), id.clone());
        let mut meeting = Meeting::new(id, lang, source, "connecting".into());
        meeting.owner_uid = owner;
        let _ = sink.send(Write::Create(Box::new(meeting.clone())));
        Self {
            meeting, sample_clock: 0, paused: false, peer: None, disconnected_at: Some(Instant::now()),
            engine: app.stt.open(lang), engine_open: true, sink, pending: Vec::new(), finished_audio: false,
            transcript: Vec::new(), highlights: Vec::new(), keys: HashMap::new(), unfinished: HashMap::new(),
            languages: BTreeMap::new(), stop: None, generating: false, final_payload: None,
        }
    }

    fn send(&self, value: Value) {
        if let Some(peer) = &self.peer { let _ = peer.tx.send(value); }
    }

    fn belongs(&self, id: Uuid) -> bool {
        self.peer.as_ref().is_some_and(|peer| peer.id == id)
    }

    fn line(&self, row: &Utterance, is_final: bool) -> Value {
        let mut value = json!({
            "type": if is_final { "final" } else { "partial" },
            "utt_id": row.utt_id, "id": row.utt_id, "speaker": row.speaker,
            "start_ms": row.start_ms, "at_ms": row.start_ms, "end_ms": row.end_ms, "text": row.text,
            "lag_ms": models::milliseconds(self.sample_clock).saturating_sub(row.end_ms),
        });
        if self.peer.as_ref().is_some_and(|peer| peer.compat) {
            value["speaker_id"] = value["speaker"].clone();
            value["speaker"] = json!(row.speaker_index());
        }
        value
    }

    fn save_state(&self) {
        let _ = self.sink.send(Write::Update(Box::new(self.meeting.clone())));
    }

    fn flush_rows(&mut self) {
        if !self.pending.is_empty() {
            let _ = self.sink.send(Write::Finals(std::mem::take(&mut self.pending)));
        }
    }

    fn accept(&mut self, epoch: u64, event: SttEvent) {
        let known = self.transcript.iter().rev().take(25).any(|row| {
            row.end_ms > event.start_ms && event.end_ms > row.start_ms
                && (row.text.eq_ignore_ascii_case(&event.text) || event.end_ms <= row.end_ms)
        });
        if known { return; }
        let key = (epoch, event.id);
        let row_id = self.keys.get(&key).cloned().unwrap_or_else(|| {
            let reusable = self.unfinished.iter()
                .filter(|(_, (old_epoch, old))| *old_epoch != epoch && old.start_ms.abs_diff(event.start_ms) <= 1200)
                .min_by_key(|(_, (_, old))| old.start_ms.abs_diff(event.start_ms)).map(|(id, _)| id.clone());
            let id = reusable.unwrap_or_else(models::id);
            self.keys.insert(key, id.clone());
            id
        });
        let max_ms = models::milliseconds(self.sample_clock);
        let start_ms = event.start_ms.min(max_ms);
        let end_ms = event.end_ms.clamp(start_ms, max_ms);
        let speaker = format!("spk_{}", event.speaker);
        let row = Utterance { utt_id: row_id.clone(), speaker: speaker.clone(), start_ms, end_ms, text: event.text };
        if event.is_final {
            self.unfinished.remove(&row_id);
            if !self.meeting.speakers.iter().any(|entry| entry.id == speaker) {
                self.meeting.speakers.push(Speaker { id: speaker, name: format!("Speaker {}", event.speaker + 1) });
            }
            if let Some(language) = event.language {
                *self.languages.entry(language).or_default() += end_ms.saturating_sub(start_ms).max(1);
            }
            self.transcript.push(row.clone());
            self.pending.push(row.clone());
            if self.pending.len() >= 20 { self.flush_rows(); }
        } else {
            self.unfinished.insert(row_id, (epoch, row.clone()));
        }
        self.send(self.line(&row, event.is_final));
    }

    fn request_stop(&mut self, make_notes: bool) {
        if self.stop.is_none() {
            self.stop = Some(make_notes);
            self.engine.finish();
        }
    }

    fn prepare_notes(&mut self, app: &App, handle: &Handle, generate: bool) {
        self.flush_rows();
        self.finished_audio = true;
        self.meeting.duration_ms = models::milliseconds(self.sample_clock);
        self.meeting.ended_at = Some(Utc::now());
        if matches!(self.meeting.lang, Lang::Auto) {
            self.meeting.detected_language = self.languages.iter().max_by_key(|(_, time)| *time).map(|(name, _)| name.clone());
        }
        self.meeting.status = Status::Processing;
        self.save_state();
        if !generate { return; }
        self.generating = true;
        let sink = self.sink.clone();
        let notify = handle.tx.clone();
        let service = app.notes.clone();
        let meeting = self.meeting.clone();
        let mut rows = self.transcript.clone();
        rows.sort_by_key(|item| (item.start_ms, item.end_ms));
        tokio::spawn(async move {
            let result = match store::flush(&sink).await {
                Ok(()) => service.notes(&meeting, &rows).await,
                Err(cause) => Err(cause),
            };
            let _ = notify.send(Command::Notes(result)).await;
        });
    }

    async fn run(mut self, mut receiver: mpsc::Receiver<Command>, app: App, handle: Handle, _permit: OwnedSemaphorePermit) {
        let mut flush_clock = time::interval(Duration::from_secs(2));
        flush_clock.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = receiver.recv() => {
                    let Some(command) = command else { break };
                    match command {
                        Command::Attach(peer, resume_bytes) => {
                            tracing::debug!(resume_bytes, "Recording socket attached");
                            self.peer = Some(peer);
                            self.disconnected_at = None;
                            for row in &self.transcript { self.send(self.line(row, true)); }
                            for (_, row) in self.unfinished.values() { self.send(self.line(row, false)); }
                            if let Some(value) = self.final_payload.clone() { self.send(value); }
                        }
                        Command::Detach(client) if self.belongs(client) => {
                            self.peer = None;
                            self.disconnected_at = Some(Instant::now());
                            self.flush_rows();
                            self.meeting.duration_ms = models::milliseconds(self.sample_clock);
                            self.save_state();
                        }
                        Command::Audio(client, samples) if self.belongs(client) && !self.paused && self.stop.is_none() => {
                            let count = samples.len() as u64;
                            if self.engine_open { self.engine.audio(samples, self.sample_clock); }
                            self.sample_clock += count;
                        }
                        Command::Pause(client, paused) if self.belongs(client) && self.stop.is_none() => self.paused = paused,
                        Command::Highlight(client, at_ms) if self.belongs(client) && self.stop.is_none() => {
                            let at_ms = at_ms.min(models::milliseconds(self.sample_clock));
                            if !self.highlights.iter().any(|item| item.at_ms == at_ms) {
                                let label = self.transcript.iter().find(|row| row.start_ms == at_ms)
                                    .map(|row| row.text.clone()).unwrap_or_default();
                                let item = Highlight { id: models::id(), at_ms, kind: "bookmark".into(), label };
                                self.highlights.push(item.clone());
                                let _ = self.sink.send(Write::Highlight(item));
                            }
                        }
                        Command::Stop(client) if self.belongs(client) => {
                            if let Some(payload) = self.final_payload.clone() { self.send(payload); }
                            else { self.request_stop(true); }
                        }
                        Command::Notes(result) => {
                            self.generating = false;
                            let payload = match result {
                                Ok(notes) => {
                                    let payload = json!({
                                        "type":"notes", "summary":notes.summary, "decisions":notes.decisions, "actions":notes.actions,
                                        "entities":notes.entities,
                                        "meeting_id":self.meeting.id, "title":self.meeting.title, "language":self.meeting.language(),
                                    });
                                    self.meeting.notes = Some(notes);
                                    self.meeting.status = Status::Ready;
                                    self.save_state();
                                    if store::flush(&self.sink).await.is_ok() { payload }
                                    else { error("notes_failed", "Could not save the notes. Your transcript is still available.") }
                                }
                                Err(cause) => {
                                    tracing::warn!(%cause, "Notes generation failed after retry");
                                    error("notes_failed", "Could not generate notes. Your transcript is still available.")
                                }
                            };
                            let mut payload = payload;
                            if payload["code"] == "notes_failed" {
                                payload["meeting_id"] = json!(self.meeting.id);
                            }
                            self.final_payload = Some(payload.clone());
                            handle.done.store(true, Ordering::Release);
                            self.send(payload);
                        }
                        _ => {}
                    }
                }
                event = self.engine.events.recv(), if self.engine_open => {
                    match event {
                        Some(EngineEvent::Speech(epoch, row)) => self.accept(epoch, row),
                        Some(EngineEvent::Provider(name, fallback)) => {
                            self.meeting.provider = name.into();
                            self.save_state();
                            if fallback {
                                if self.peer.as_ref().is_some_and(|peer| !peer.compat) {
                                    self.send(error("provider_fallback", "The session switched to the offline speech model."));
                                }
                                tracing::info!(provider = name, "Speech provider fallback active");
                            }
                        }
                        Some(EngineEvent::Failed) => self.send(error("stt_failed", "Transcription stopped. Existing transcript lines can still be saved.")),
                        None => self.engine_open = false,
                    }
                }
                _ = flush_clock.tick() => {
                    self.flush_rows();
                    if self.disconnected_at.is_some_and(|time| time.elapsed() >= Duration::from_secs(45)) {
                        if self.finished_audio && !self.generating { break; }
                        if self.stop.is_none() { self.request_stop(false); }
                    }
                }
            }
            if !self.finished_audio && !self.engine_open {
                if let Some(generate) = self.stop {
                    self.prepare_notes(&app, &handle, generate);
                    if !generate { break; }
                }
            }
        }
        self.flush_rows();
    }
}
