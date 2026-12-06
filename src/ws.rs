use crate::models::{Notes, Source, Utterance};
use futures::{FutureExt, SinkExt, StreamExt};
use gloo_net::websocket::{futures::WebSocket, Message, State};
use gloo_timers::future::TimeoutFuture;
use serde::Deserialize;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen_futures::spawn_local;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerEvent {
    Partial {
        #[serde(flatten)]
        row: Utterance,
        #[serde(default)]
        lag_ms: Option<u32>,
    },
    Final {
        #[serde(flatten)]
        row: Utterance,
        #[serde(default)]
        lag_ms: Option<u32>,
    },
    Notes {
        #[serde(flatten)]
        notes: Notes,
        #[serde(default, alias = "id")]
        meeting_id: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        language: Option<String>,
    },
    Error {
        message: String,
        #[serde(default)]
        meeting_id: Option<String>,
    },
}

#[derive(Clone)]
enum Frame {
    Audio(Vec<u8>),
    Control(String),
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<Frame>,
    audio_bytes_sent: u64,
    stopped: bool,
    closed: bool,
}

#[derive(Clone)]
pub struct Socket(Rc<RefCell<Queue>>);

impl Socket {
    pub fn connect(
        url: String,
        language: String,
        source: Source,
        session: String,
        account: String,
        mut on_event: impl FnMut(ServerEvent) + 'static,
        mut on_connection: impl FnMut(bool) + 'static,
    ) -> Self {
        let queue = Rc::new(RefCell::new(Queue::default()));
        let pending = queue.clone();
        spawn_local(async move {
            if !account.is_empty() {
                if let Err(message) = crate::api::verify_private_session(&account).await {
                    if !pending.borrow().closed { on_event(ServerEvent::Error { message, meeting_id: None }); }
                    return;
                }
            }
            let mut delay = 250;
            while !pending.borrow().closed {
                let token = match crate::auth::token(&account).await {
                    Ok(token) => token,
                    Err(message) => {
                        on_event(ServerEvent::Error { message, meeting_id: None });
                        return;
                    }
                };
                if pending.borrow().closed { return; }
                let Ok(socket) = WebSocket::open(&url) else {
                    on_connection(false);
                    TimeoutFuture::new(delay).await;
                    delay = (delay * 2).min(4000);
                    continue;
                };
                let mut tries = 0;
                while matches!(socket.state(), State::Connecting) && tries < 240 && !pending.borrow().closed {
                    TimeoutFuture::new(50).await;
                    tries += 1;
                }
                if pending.borrow().closed {
                    let _ = socket.close(Some(1000), None);
                    break;
                }
                if matches!(socket.state(), State::Open) {
                    let resume_bytes = pending.borrow().audio_bytes_sent;
                    let stopped = pending.borrow().stopped;
                    let start = json!({
                        "type": "start", "lang": language, "source": source.protocol(),
                        "session_id": session, "resume_bytes": resume_bytes, "id_token": token
                    });
                    let (mut sink, mut incoming) = socket.split();
                    if sink.send(Message::Text(start.to_string())).await.is_ok() {
                        on_connection(true);
                        delay = 250;
                        if stopped && sink.send(Message::Text(json!({ "type": "stop" }).to_string())).await.is_err() {
                            on_connection(false);
                            continue;
                        }
                        'connected: loop {
                            if pending.borrow().closed {
                                let _ = sink.close().await;
                                return;
                            }
                            for _ in 0..20 {
                                let frame = pending.borrow().frames.front().cloned();
                                let Some(frame) = frame else { break };
                                let (message, byte_count, is_stop) = match frame {
                                    Frame::Audio(bytes) => {
                                        let count = bytes.len() as u64;
                                        (Message::Bytes(bytes), count, false)
                                    }
                                    Frame::Control(text) => {
                                        let is_stop = text == r#"{"type":"stop"}"#;
                                        (Message::Text(text), 0, is_stop)
                                    }
                                };
                                if sink.send(message).await.is_err() {
                                    break 'connected;
                                }
                                let mut queue = pending.borrow_mut();
                                queue.frames.pop_front();
                                queue.audio_bytes_sent += byte_count;
                                queue.stopped |= is_stop;
                            }
                            let event = incoming.next().fuse();
                            let tick = TimeoutFuture::new(35).fuse();
                            futures::pin_mut!(event, tick);
                            futures::select! {
                                item = event => match item {
                                    Some(Ok(Message::Text(text))) => {
                                        if let Ok(event) = serde_json::from_str::<ServerEvent>(&text) {
                                            on_event(event);
                                        }
                                    }
                                    Some(Ok(Message::Bytes(_))) => (),
                                    Some(Err(_)) | None => break 'connected,
                                },
                                _ = tick => (),
                            }
                        }
                    }
                } else {
                    let _ = socket.close(Some(1000), None);
                }
                if !pending.borrow().closed {
                    on_connection(false);
                    TimeoutFuture::new(delay).await;
                    delay = (delay * 2).min(4000);
                }
            }
        });
        Self(queue)
    }

    pub fn audio(&self, bytes: Vec<u8>) {
        let mut queue = self.0.borrow_mut();
        if !queue.closed {
            queue.frames.push_back(Frame::Audio(bytes));
        }
    }

    pub fn send(&self, control: Value) {
        let mut queue = self.0.borrow_mut();
        if !queue.closed {
            queue.frames.push_back(Frame::Control(control.to_string()));
        }
    }

    pub fn close(&self) {
        let mut queue = self.0.borrow_mut();
        queue.closed = true;
        queue.frames.clear();
    }
}
