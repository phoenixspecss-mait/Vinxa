use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const COLORS: [&str; 6] = ["#ff8a3d", "#ff3d8b", "#1f9d6b", "#2f5bff", "#8a4fff", "#0f8fa3"];

#[derive(Clone, PartialEq, Eq)]
pub enum RecorderState {
    Idle,
    RequestingPermission,
    Live,
    Paused,
    Processing,
    Ready,
    Error(String),
}

impl RecorderState {
    pub fn is_recording(&self) -> bool {
        matches!(self, Self::Live | Self::Paused)
    }

    pub fn robot_mode(&self) -> &'static str {
        match self {
            Self::Live => "listening",
            Self::Processing => "processing",
            Self::Ready => "quote",
            _ => "idle",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Mic,
    Tab,
}

impl Source {
    pub fn protocol(self) -> &'static str {
        match self {
            Self::Mic => "mic",
            Self::Tab => "tab",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Utterance {
    pub id: String,
    #[serde(default)]
    pub speaker: usize,
    pub text: String,
    pub at_ms: u64,
    #[serde(default)]
    pub end_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Highlight {
    pub at_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub text: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ActionItem {
    pub task: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub due: String,
    pub at_ms: u64,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub confirmed: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct MemoryEntity {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub project: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Notes {
    pub summary: String,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    #[serde(default)]
    pub actions: Vec<ActionItem>,
    #[serde(default)]
    pub entities: Vec<MemoryEntity>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct Meeting {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub language: String,
    pub notes: Notes,
    #[serde(default)]
    pub transcript: Vec<Utterance>,
    #[serde(default)]
    pub speakers: HashMap<usize, String>,
    #[serde(default)]
    pub highlights: Vec<Highlight>,
    #[serde(skip)]
    pub demo: bool,
}

pub fn clock(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

pub fn speaker_name(names: &HashMap<usize, String>, index: usize) -> String {
    names.get(&index).cloned().unwrap_or_else(|| format!("Speaker {}", index + 1))
}

pub fn language_name(code: &str) -> &str {
    match code {
        "" | "auto" => "Auto",
        "en" => "English",
        "hi" => "Hindi",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        _ => code,
    }
}

pub fn unique_id() -> String {
    let mut bytes = [0_u8; 16];
    if let Ok(crypto) = leptos::window().crypto() {
        if crypto.get_random_values_with_u8_array(&mut bytes).is_ok() {
            return bytes.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().concat();
        }
    }
    format!("{:016x}{:016x}", js_sys::Date::now() as u64, (js_sys::Math::random() * f64::from(u32::MAX)) as u64)
}

pub fn date_today() -> String {
    let date = js_sys::Date::new_0();
    format!("{:04}-{:02}-{:02}", date.get_full_year(), date.get_month() + 1, date.get_date())
}

pub const SCRIPT: [(u64, u64, usize, &str); 8] = [
    (300, 2250, 0, "Quick check-in on the April pilot. Can we lock the launch scope today?"),
    (2540, 4700, 1, "Yes. Let's invite ten teams on Thursday and keep the rest on the waitlist."),
    (5000, 7160, 0, "Agreed. We'll keep pilot pricing flat and revisit it after the first feedback round."),
    (7440, 10000, 1, "I'll send the invite and onboarding checklist to those ten teams by Wednesday."),
    (10400, 12600, 0, "I'll draft the feedback form by Thursday morning so we can attach it to the kickoff."),
    (12950, 15100, 1, "Can we review activation and feedback on Monday? I'll bring the first numbers."),
    (15500, 17300, 0, "Monday works. Let's use activation and feedback to decide whether to open the waitlist."),
    (17700, 19400, 1, "Perfect. I'll put the review on the calendar today."),
];

pub fn script_row(index: usize, text: String) -> Utterance {
    let (at_ms, end_ms, speaker, _) = SCRIPT[index];
    Utterance { id: format!("sample-{index}"), speaker, text, at_ms, end_ms }
}

pub fn demo_notes() -> Notes {
    Notes {
        summary: "The team will launch the April pilot with ten teams on Thursday and keep pricing flat. They’ll review activation and feedback on Monday before deciding whether to open the waitlist.".into(),
        decisions: vec![
            Decision { text: "Invite ten teams on Thursday and keep the waitlist closed.".into(), at_ms: 2540 },
            Decision { text: "Keep pilot pricing flat through the first feedback round.".into(), at_ms: 5000 },
            Decision { text: "Use activation and feedback to decide when to expand.".into(), at_ms: 15500 },
        ],
        actions: vec![
            ActionItem { task: "Send pilot invites and the onboarding checklist.".into(), owner: "Noah".into(), due: "Wednesday".into(), at_ms: 7440, done: false, confirmed: false },
            ActionItem { task: "Draft the pilot feedback form.".into(), owner: "Maya".into(), due: "Thursday".into(), at_ms: 10400, done: false, confirmed: false },
            ActionItem { task: "Schedule the review and bring the first activation numbers.".into(), owner: "Noah".into(), due: "Monday".into(), at_ms: 12950, done: false, confirmed: false },
        ],
        entities: vec![
            MemoryEntity { kind: "project".into(), label: "April pilot".into(), project: String::new(), at_ms: 0 },
            MemoryEntity { kind: "idea".into(), label: "Open the waitlist after the feedback review".into(), project: "April pilot".into(), at_ms: 15500 },
        ],
    }
}

pub fn demo_meeting() -> Meeting {
    Meeting {
        id: "demo".into(),
        title: "April pilot check-in".into(),
        date: "2026-04-07".into(),
        duration_ms: SCRIPT.last().map_or(0, |row| row.1),
        language: "en".into(),
        notes: demo_notes(),
        transcript: SCRIPT.iter().enumerate().map(|(index, row)| script_row(index, row.3.into())).collect(),
        speakers: HashMap::from([(0, "Maya".into()), (1, "Noah".into())]),
        highlights: Vec::new(),
        demo: true,
    }
}
