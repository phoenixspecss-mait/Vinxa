use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const RATE: u64 = 16_000;

pub fn milliseconds(samples: u64) -> u64 {
    samples.saturating_mul(1000) / RATE
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        && !(id.starts_with("__") && id.ends_with("__"))
}

pub fn id() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn share_token() -> String {
    let mut bytes = [0; 24];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(&Uuid::new_v4().as_bytes()[..8]);
    URL_SAFE_NO_PAD.encode(bytes)
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Auto,
    En,
    Hi,
    Es,
    Fr,
    De,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto", Self::En => "en", Self::Hi => "hi",
            Self::Es => "es", Self::Fr => "fr", Self::De => "de",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source { Tab, Mic }

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Client {
    Start {
        lang: Lang,
        source: Source,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        resume_bytes: u64,
        #[serde(default)]
        id_token: Option<String>,
    },
    Pause { paused: Option<bool> },
    Stop,
    Highlight { at_ms: u64 },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Decision {
    pub text: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Action {
    pub task: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub due: String,
    pub at_ms: u64,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MemoryEntity {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub project: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Notes {
    pub summary: String,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default)]
    pub entities: Vec<MemoryEntity>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Answer {
    pub answer: String,
    #[serde(default)]
    pub citations: Vec<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Utterance {
    pub utt_id: String,
    pub speaker: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl Utterance {
    pub fn speaker_index(&self) -> usize {
        self.speaker.strip_prefix("spk_").and_then(|value| value.parse().ok()).unwrap_or(0)
    }

    pub fn frontend(&self) -> Value {
        json!({"id": self.utt_id, "speaker": self.speaker_index(), "at_ms": self.start_ms, "end_ms": self.end_ms, "text": self.text})
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Highlight {
    pub id: String,
    pub at_ms: u64,
    pub kind: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Speaker {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status { Live, Processing, Ready }

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Meeting {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub owner_uid: Option<String>,
    pub title: String,
    pub lang: Lang,
    #[serde(default)]
    pub detected_language: Option<String>,
    pub source: Source,
    pub created_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub duration_ms: u64,
    pub status: Status,
    pub provider: String,
    pub speakers: Vec<Speaker>,
    pub notes: Option<Notes>,
    pub share_token: Option<String>,
}

impl Meeting {
    pub fn new(id: String, lang: Lang, source: Source, provider: String) -> Self {
        Self {
            id, owner_uid: None, title: "Untitled meeting".into(), lang, detected_language: None,
            source, provider, created_at: Utc::now(), ended_at: None, duration_ms: 0,
            status: Status::Live, notes: None, share_token: None, speakers: Vec::new(),
        }
    }

    pub fn language(&self) -> &str {
        self.detected_language.as_deref().unwrap_or(self.lang.code())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Share {
    pub meeting_id: String,
    pub created_at: DateTime<Utc>,
    pub revoked: bool,
}

pub struct CompleteMeeting {
    pub meeting: Meeting,
    pub utterances: Vec<Utterance>,
    pub highlights: Vec<Highlight>,
}

impl CompleteMeeting {
    pub fn payload(&self, shared_id: Option<&str>) -> Value {
        let meeting = &self.meeting;
        let speakers = meeting.speakers.iter().enumerate()
            .map(|(i, spk)| (spk.id.strip_prefix("spk_").and_then(|s| s.parse().ok()).unwrap_or(i), &spk.name))
            .collect::<BTreeMap<_, _>>();
        let fallback = Notes::default();
        let mut response = json!({
            "id": shared_id.unwrap_or(&meeting.id),
            "title": meeting.title, "created_at": meeting.created_at,
            "ended_at": meeting.ended_at, "date": meeting.created_at.format("%Y-%m-%d").to_string(),
            "duration_ms": meeting.duration_ms, "lang": meeting.lang, "language": meeting.language(),
            "status": meeting.status, "speakers": speakers, "speaker_profiles": meeting.speakers,
            "utterances": self.utterances, "transcript": self.utterances.iter().map(Utterance::frontend).collect::<Vec<_>>(),
            "highlights": self.highlights.iter().map(|item| json!({
                "id":item.id, "at_ms":item.at_ms, "kind":item.kind, "label":item.label, "text":item.label
            })).collect::<Vec<_>>(),
            "notes": meeting.notes.as_ref().unwrap_or(&fallback)
        });
        if shared_id.is_none() {
            response["source"] = json!(meeting.source);
            response["provider"] = json!(meeting.provider);
            response["share_token"] = json!(meeting.share_token);
        }
        response
    }
}
