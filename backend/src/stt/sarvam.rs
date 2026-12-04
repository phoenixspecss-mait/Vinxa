use super::{SttConfig, SttEvent, SttProvider, SttSession};
use crate::{config::Sarvam, models::{milliseconds, Lang}};
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio::net::TcpStream;
use tokio_tungstenite::{connect_async, tungstenite::{client::IntoClientRequest, http::HeaderValue, Message}, MaybeTlsStream, WebSocketStream};

pub struct SarvamProvider(pub Sarvam);

struct Session {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    offset: u64,
    sent: u64,
    from: u64,
    turn: usize,
    speakers: HashMap<String, usize>,
}

#[async_trait]
impl SttProvider for SarvamProvider {
    fn name(&self) -> &'static str { "sarvam" }

    async fn start(&self, config: SttConfig) -> Result<Box<dyn SttSession>> {
        let mut url = self.0.url.clone();
        let preserved = url.query_pairs().into_owned().filter(|(key, _)| {
            !["language_code", "model", "encoding", "sample_rate", "return_timestamps"].contains(&key.as_str())
        }).collect::<Vec<_>>();
        url.set_query(None);
        url.query_pairs_mut().extend_pairs(preserved).extend_pairs([
            ("language_code", match config.language { Lang::Hi => "hi-IN", _ => "auto" }),
            ("model", self.0.model.as_str()), ("encoding", "linear16"),
            ("sample_rate", "16000"), ("return_timestamps", "true"),
        ]);
        let mut request = url.as_str().into_client_request()?;
        let mut header = HeaderValue::from_str(&self.0.key).context("Invalid Sarvam key format")?;
        header.set_sensitive(true);
        request.headers_mut().insert("api-subscription-key", header);
        // Dependencies can enable both rustls crypto providers. Select one before
        // tungstenite constructs its TLS client, respecting any existing default.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (ws, _) = connect_async(request).await.map_err(|error| {
            if let tokio_tungstenite::tungstenite::Error::Http(response) = &error {
                return anyhow!("Sarvam WebSocket handshake returned HTTP {}", response.status());
            }
            anyhow!("Sarvam WebSocket handshake failed: {error}")
        })?;
        let offset = milliseconds(config.offset_samples);
        let mut session = Session { ws, offset, sent: offset, from: offset, turn: 0, speakers: HashMap::new() };
        loop {
            let value = session.receive().await?.ok_or_else(|| anyhow!("Sarvam closed before session.begin"))?;
            match value["event"].as_str() {
                Some("session.begin") => return Ok(Box::new(session)),
                Some("error") => bail!("Sarvam rejected the transcription session"),
                _ => {}
            }
        }
    }
}

impl Session {
    async fn receive(&mut self) -> Result<Option<Value>> {
        while let Some(frame) = self.ws.next().await {
            match frame? {
                Message::Text(text) => return Ok(Some(serde_json::from_str(&text)?)),
                Message::Close(_) => return Ok(None),
                Message::Ping(_) => self.ws.flush().await?,
                _ => {}
            }
        }
        Ok(None)
    }

    async fn send(&mut self, value: Value) -> Result<()> {
        self.ws.send(Message::Text(value.to_string().into())).await?;
        Ok(())
    }

    fn timestamp(&self, value: &Value, base: &str, seconds: &str) -> Option<u64> {
        let ms = value.get(base).and_then(Value::as_u64).or_else(|| {
            value.get(seconds).and_then(Value::as_f64).filter(|number| number.is_finite() && *number >= 0.0)
                .map(|number| (1000.0 * number).round() as u64)
        })?;
        Some(self.offset.saturating_add(ms).min(self.sent))
    }
}

#[async_trait]
impl SttSession for Session {
    async fn send_audio(&mut self, pcm: &[i16], at_sample: u64) -> Result<()> {
        let bytes: Vec<_> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        self.sent = milliseconds(at_sample + pcm.len() as u64);
        self.send(json!({"event":"audio_input", "audio": STANDARD.encode(bytes)})).await
    }

    async fn next_event(&mut self) -> Result<Option<SttEvent>> {
        while let Some(value) = self.receive().await? {
            let Some(kind) = value["event"].as_str() else { continue };
            match kind {
                "session.end" => return Ok(None),
                "error" if value["is_fatal"].as_bool().unwrap_or(true) => bail!("Sarvam closed the transcription session"),
                "vad.speech_start" => {
                    self.from = self.timestamp(&value, "start_ms", "start_s").unwrap_or(self.sent);
                }
                "transcript.partial" | "transcript.final" => {
                    let Some(text) = value["text"].as_str().filter(|text| !text.trim().is_empty()) else { continue };
                    let is_final = kind == "transcript.final";
                    let key = value.get("speaker_id").or_else(|| value.get("speaker"))
                        .or_else(|| value.get("words").and_then(|words| words.get(0)).and_then(|word| word.get("speaker")));
                    let speaker = key.map_or(0, |key| {
                        let next = self.speakers.len();
                        *self.speakers.entry(key.to_string()).or_insert(next)
                    });
                    let start_ms = self.timestamp(&value, "start_ms", "start_s").unwrap_or(self.from).min(self.sent);
                    let end_ms = self.timestamp(&value, "end_ms", "end_s").unwrap_or(self.sent).max(start_ms);
                    let id = self.turn.to_string();
                    if is_final {
                        self.turn += 1;
                        self.from = end_ms;
                    }
                    return Ok(Some(SttEvent {
                        id, speaker, start_ms, end_ms, text: text.trim().to_owned(),
                        language: value["language"].as_str().map(str::to_owned), is_final,
                    }));
                }
                _ => {}
            }
        }
        Err(anyhow!("Sarvam closed without a session.end event"))
    }

    async fn finish(&mut self) -> Result<()> {
        self.send(json!({"event":"end"})).await
    }

    async fn keepalive(&mut self) -> Result<()> {
        self.send(json!({"event":"ping"})).await
    }
}
