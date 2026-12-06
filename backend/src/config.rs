use anyhow::{bail, ensure, Context, Result};
use axum::http::HeaderValue;
use std::{env, net::SocketAddr, path::{Path, PathBuf}};
use url::Url;

#[derive(Clone)]
pub struct Sarvam {
    pub key: String,
    pub url: Url,
    pub model: String,
}

#[derive(Clone)]
pub struct Llm {
    pub key: String,
    pub url: Url,
    pub model: String,
    pub language: Option<String>,
}

#[derive(Clone)]
pub struct Models {
    pub streaming: PathBuf,
    pub whisper: PathBuf,
    pub vad: PathBuf,
    pub speaker: PathBuf,
}

pub enum StoreMode {
    Memory,
    Firestore { project: String, credentials: PathBuf },
}

pub struct Config {
    pub bind: SocketAddr,
    pub origins: Vec<HeaderValue>,
    pub primary_origin: String,
    pub tunnel_url: Option<Url>,
    pub sarvam: Option<Sarvam>,
    pub llm: Option<Llm>,
    pub models: Models,
    pub store: StoreMode,
    pub firebase_auth: Option<(String, String)>,
    pub mock: bool,
    pub force_fallback: bool,
}

fn setting(key: &str) -> Option<String> {
    env::var(key).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
}

fn default(key: &str, value: &str) -> String {
    setting(key).unwrap_or_else(|| value.to_owned())
}

fn required(key: &str) -> Result<String> {
    setting(key).with_context(|| format!("Set {key} in the backend environment"))
}

fn url(value: &str, name: &str, scheme: &str) -> Result<Url> {
    let parsed = Url::parse(value).ok().with_context(|| format!("{name} is not a URL"))?;
    ensure!(parsed.scheme() == scheme && parsed.host().is_some() && parsed.username().is_empty()
        && parsed.password().is_none() && parsed.fragment().is_none(), "{name} must be a {scheme} URL without embedded credentials");
    Ok(parsed)
}

pub fn load_env() -> Result<()> {
    let backend = Path::new(".env");
    if backend.is_file() {
        dotenvy::from_path(backend).map_err(|_| anyhow::anyhow!("Could not parse the backend .env"))?;
    }
    let project = Path::new("../.env");
    if setting("SARVAM_API_KEY").is_none() && project.is_file() {
        for entry in dotenvy::from_path_iter(project).map_err(|_| anyhow::anyhow!("Could not open the project .env"))? {
            let (name, value) = entry.map_err(|_| anyhow::anyhow!("Invalid assignment in the project .env"))?;
            if name == "SARVAM_API_KEY" && !value.trim().is_empty() {
                env::set_var("SARVAM_API_KEY", value);
                break;
            }
        }
    }
    Ok(())
}

impl Sarvam {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            key: required("SARVAM_API_KEY")?,
            url: url(&required("SARVAM_WS_URL")?, "SARVAM_WS_URL", "wss")?,
            model: required("SARVAM_MODEL")?,
        })
    }
}

impl Models {
    pub fn from_env() -> Self {
        Self {
            streaming: default("SHERPA_STREAMING_MODEL_DIR", "./models/sherpa-onnx-streaming-zipformer-en-2023-06-26").into(),
            whisper: default("SHERPA_WHISPER_MODEL_DIR", "./models/sherpa-onnx-whisper-base").into(),
            vad: default("SHERPA_VAD_MODEL", "./models/silero_vad.onnx").into(),
            speaker: default("SHERPA_SPEAKER_MODEL", "./models/speaker_embedding.onnx").into(),
        }
    }
}

impl Config {
    pub fn read(mock: bool, force_fallback: bool) -> Result<Self> {
        load_env()?;
        let dev = default("DEV", "0") == "1";
        let bind = if setting("RENDER").as_deref() == Some("true") {
            let port = default("PORT", "10000").parse::<u16>().context("Invalid Render PORT")?;
            ensure!(port != 0, "Render PORT must be greater than zero");
            SocketAddr::from(([0, 0, 0, 0], port))
        } else {
            let bind: SocketAddr = default("BIND_ADDR", "127.0.0.1:8080").parse().context("Invalid BIND_ADDR")?;
            ensure!(bind.ip().is_loopback(), "BIND_ADDR must be loopback for Cloudflare Tunnel");
            bind
        };
        let raw = match (setting("FRONTEND_ORIGIN"), dev || mock) {
            (Some(value), _) => value,
            (None, true) => "http://127.0.0.1:8080".into(),
            (None, false) => bail!("Set FRONTEND_ORIGIN to the deployed frontend origin"),
        };
        let mut origins = Vec::new();
        for origin in raw.split(',').map(str::trim).filter(|value| !value.is_empty()) {
            let parsed = Url::parse(origin).ok().context("Invalid entry in FRONTEND_ORIGIN")?;
            ensure!(parsed.host().is_some() && (parsed.scheme() == "https" || (dev || mock) && parsed.scheme() == "http")
                && parsed.path() == "/" && parsed.query().is_none() && parsed.fragment().is_none()
                && parsed.username().is_empty() && parsed.password().is_none(), "FRONTEND_ORIGIN entries must be origins, with no path or query");
            let canonical = parsed.origin().ascii_serialization();
            let header = HeaderValue::from_str(&canonical)?;
            if !origins.contains(&header) {
                origins.push(header);
            }
        }
        let primary_origin = origins.first().context("FRONTEND_ORIGIN is empty")?.to_str()?.to_owned();
        if dev {
            for raw in ["http://localhost:8080", "http://127.0.0.1:8080"] {
                let header = HeaderValue::from_static(raw);
                if !origins.contains(&header) {
                    origins.push(header);
                }
            }
        }
        let sarvam = if mock || force_fallback {
            None
        } else {
            Some(Sarvam::from_env()?)
        };
        let llm = if mock {
            None
        } else {
            let endpoint = url(&default("LLM_URL", "https://api.openai.com/v1/chat/completions"), "LLM_URL", "https")?;
            let key = match setting("LLM_API_KEY") {
                Some(key) => key,
                None if endpoint.host_str() == Some("api.sarvam.ai")
                    && endpoint.port_or_known_default() == Some(443)
                    && matches!(endpoint.path(), "/v1/chat/completions" | "/v2/chat/completions") =>
                {
                    required("SARVAM_API_KEY")?
                }
                None => required("LLM_API_KEY")?,
            };
            Some(Llm {
                key,
                url: endpoint,
                model: default("LLM_MODEL", "gpt-4.1-mini"),
                language: setting("NOTES_LANG"),
            })
        };
        let store = match default("STORE", if mock { "memory" } else { "firestore" }).as_str() {
            "memory" => StoreMode::Memory,
            "firestore" => StoreMode::Firestore {
                project: required("FIREBASE_PROJECT_ID")?,
                credentials: PathBuf::from(required("GOOGLE_APPLICATION_CREDENTIALS")?),
            },
            _ => bail!("STORE must be memory or firestore"),
        };
        let firebase_auth = setting("FIREBASE_AUTH_API_KEY")
            .map(|key| -> Result<_> { Ok((required("FIREBASE_PROJECT_ID")?, key)) })
            .transpose()?;
        Ok(Self {
            bind, origins, primary_origin, firebase_auth,
            tunnel_url: setting("TUNNEL_URL").map(|address| url(&address, "TUNNEL_URL", "https")).transpose()?,
            sarvam, llm, store, mock, force_fallback,
            models: Models::from_env(),
        })
    }
}
