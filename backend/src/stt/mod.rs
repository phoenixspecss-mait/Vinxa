pub mod sarvam;
#[cfg(feature = "native-stt")]
pub mod sherpa_streaming;
#[cfg(feature = "native-stt")]
pub mod sherpa_whisper;

use crate::{config::Config, models::{milliseconds, Lang, RATE}};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::sync::mpsc;

#[derive(Clone, Copy)]
pub struct SttConfig {
    pub language: Lang,
    pub offset_samples: u64,
}

#[derive(Clone, Debug)]
pub struct SttEvent {
    pub id: String,
    pub speaker: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub language: Option<String>,
    pub is_final: bool,
}

#[async_trait]
pub trait SttProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn start(&self, config: SttConfig) -> Result<Box<dyn SttSession>>;
}

#[async_trait]
pub trait SttSession: Send {
    async fn send_audio(&mut self, pcm: &[i16], at_sample: u64) -> Result<()>;
    async fn next_event(&mut self) -> Result<Option<SttEvent>>;
    async fn finish(&mut self) -> Result<()>;
    async fn keepalive(&mut self) -> Result<()> { Ok(()) }
}

type Provider = Arc<dyn SttProvider>;

#[derive(Clone)]
pub struct SttRouter {
    mock: Option<Provider>,
    force_fallback: bool,
    sarvam: Option<Provider>,
    streaming: Option<Provider>,
    whisper: Option<Provider>,
}

impl SttRouter {
    pub async fn load(config: &Config) -> Result<Self> {
        if config.mock {
            return Ok(Self { mock: Some(Arc::new(MockProvider)), force_fallback: false, sarvam: None, streaming: None, whisper: None });
        }
        #[cfg(feature = "native-stt")]
        {
            let paths = config.models.clone();
            let (streaming, whisper) = tokio::task::spawn_blocking(move || {
                let streaming = sherpa_streaming::SherpaStreamingProvider::load(&paths.streaming, &paths.speaker)?;
                streaming.warmup()?;
                let whisper = sherpa_whisper::SherpaWhisperProvider::load(&paths.whisper, &paths.vad)?;
                whisper.warmup()?;
                Ok::<_, anyhow::Error>((streaming, whisper))
            }).await.context("Sherpa model initialization task failed")??;
            Ok(Self {
                mock: None,
                force_fallback: config.force_fallback,
                sarvam: config.sarvam.clone().map(|cfg| Arc::new(sarvam::SarvamProvider(cfg)) as Provider),
                streaming: Some(Arc::new(streaming)),
                whisper: Some(Arc::new(whisper)),
            })
        }
        #[cfg(not(feature = "native-stt"))]
        {
            anyhow::bail!("Live transcription requires the native-stt build feature")
        }
    }

    fn providers(&self, language: Lang) -> Result<(Provider, Option<Provider>)> {
        if let Some(mock) = &self.mock { return Ok((mock.clone(), None)); }
        let whisper = self.whisper.clone().context("Whisper is unavailable")?;
        Ok(match language {
            Lang::En => (self.streaming.clone().context("Streaming Sherpa is unavailable")?, Some(whisper)),
            Lang::Hi | Lang::Auto => match &self.sarvam {
                Some(sarvam) => (sarvam.clone(), Some(whisper)),
                None => (whisper, None),
            },
            Lang::Es | Lang::Fr | Lang::De => (whisper, None),
        })
    }

    pub fn open(&self, language: Lang) -> Engine {
        let (input, frames) = mpsc::unbounded_channel();
        let (output, events) = mpsc::unbounded_channel();
        let this = self.clone();
        tokio::spawn(async move {
            if let Err(error) = this.run(language, frames, output.clone()).await {
                tracing::warn!(kind = %error, "Transcription session ended before completion");
                let _ = output.send(EngineEvent::Failed);
            }
        });
        Engine { input, events }
    }

    async fn run(&self, language: Lang, mut frames: mpsc::UnboundedReceiver<Command>, output: mpsc::UnboundedSender<EngineEvent>) -> Result<()> {
        let (mut provider, mut fallback) = self.providers(language)?;
        let mut epoch = 0_u64;
        let mut reconnected = false;
        let mut ring = VecDeque::<Frame>::new();
        let (mut session, first_fallback) = match connect(&provider, language, &ring).await {
            Ok(session) => (session, self.force_fallback && matches!(language, Lang::Hi | Lang::Auto)),
            Err(error) => {
                tracing::warn!(provider = provider.name(), cause = %error, "Primary STT start failed");
                provider = fallback.take().ok_or(error)?;
                epoch += 1;
                (connect(&provider, language, &ring).await?, true)
            }
        };
        let _ = output.send(EngineEvent::Provider(provider.name(), first_fallback));
        let mut keepalive = tokio::time::interval(Duration::from_secs(20));
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        keepalive.tick().await;

        let mut finishing = false;
        loop {
            let error = if finishing {
                match tokio::time::timeout(Duration::from_secs(12), session.next_event()).await {
                    Ok(Ok(Some(event))) => {
                        if output.send(EngineEvent::Speech(epoch, event)).is_err() { return Ok(()); }
                        continue;
                    }
                    Ok(Ok(None)) => return Ok(()),
                    Ok(Err(error)) => error,
                    Err(_) => anyhow!("Provider finalization timed out"),
                }
            } else {
                tokio::select! {
                    command = frames.recv() => match command {
                        Some(Command::Audio(frame)) => {
                            let end = frame.at + frame.samples.len() as u64;
                            ring.push_back(frame);
                            while ring.front().is_some_and(|frame| frame.at + frame.samples.len() as u64 <= end.saturating_sub(5 * RATE)) {
                                ring.pop_front();
                            }
                            let frame = ring.back().unwrap();
                            match transmit(&mut *session, &frame.samples, frame.at).await {
                                Ok(()) => continue,
                                Err(error) => error,
                            }
                        }
                        Some(Command::Finish) => {
                            finishing = true;
                            match finish(&mut *session).await {
                                Ok(()) => continue,
                                Err(error) => error,
                            }
                        }
                        None => return Ok(()),
                    },
                    speech = session.next_event() => match speech {
                        Ok(Some(event)) => {
                            if output.send(EngineEvent::Speech(epoch, event)).is_err() { return Ok(()); }
                            continue;
                        }
                        Ok(None) => anyhow!("Speech provider disconnected"),
                        Err(error) => error,
                    },
                    _ = keepalive.tick() => {
                        match tokio::time::timeout(Duration::from_secs(4), session.keepalive()).await {
                            Ok(Ok(())) => continue,
                            Ok(Err(error)) => error,
                            Err(_) => anyhow!("Speech provider keepalive timed out"),
                        }
                    }
                }
            };
            tracing::warn!(provider = provider.name(), "Speech provider interrupted");
            epoch += 1;
            if provider.name() == "sarvam" && !reconnected {
                reconnected = true;
                tokio::time::sleep(Duration::from_millis(450)).await;
                if let Ok(replacement) = connect(&provider, language, &ring).await {
                    session = replacement;
                    if !finishing || finish(&mut *session).await.is_ok() { continue; }
                }
            }
            provider = fallback.take().ok_or(error)?;
            session = connect(&provider, language, &ring).await?;
            let _ = output.send(EngineEvent::Provider(provider.name(), true));
            if finishing { finish(&mut *session).await?; }
        }
    }
}

async fn transmit(session: &mut dyn SttSession, pcm: &[i16], offset: u64) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), session.send_audio(pcm, offset)).await.context("STT write timed out")?
}

async fn finish(session: &mut dyn SttSession) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), session.finish()).await.context("STT finish timed out")?
}

async fn connect(provider: &Provider, language: Lang, ring: &VecDeque<Frame>) -> Result<Box<dyn SttSession>> {
    let offset_samples = ring.front().map_or(0, |frame| frame.at);
    let mut session = tokio::time::timeout(Duration::from_secs(7), provider.start(SttConfig { language, offset_samples }))
        .await.context("STT start timed out")??;
    for frame in ring {
        transmit(&mut *session, &frame.samples, frame.at).await?;
    }
    Ok(session)
}

struct Frame { at: u64, samples: Vec<i16> }

enum Command { Audio(Frame), Finish }

pub enum EngineEvent {
    Provider(&'static str, bool),
    Speech(u64, SttEvent),
    Failed,
}

pub struct Engine {
    input: mpsc::UnboundedSender<Command>,
    pub events: mpsc::UnboundedReceiver<EngineEvent>,
}

impl Engine {
    pub fn audio(&self, samples: Vec<i16>, at: u64) {
        let _ = self.input.send(Command::Audio(Frame { at, samples }));
    }

    pub fn finish(&self) {
        let _ = self.input.send(Command::Finish);
    }
}

#[cfg(feature = "native-stt")]
pub(crate) fn model(dir: &std::path::Path, prefixes: &[&str], suffix: &str) -> Result<String> {
    let mut paths = std::fs::read_dir(dir).with_context(|| format!("Could not read {}", dir.display()))?
        .filter_map(|item| item.ok().map(|item| item.path()))
        .filter(|path| path.is_file() && path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            prefixes.iter().any(|prefix| name.starts_with(prefix)) && name.ends_with(suffix)
        })).collect::<Vec<_>>();
    paths.sort_by_key(|path| (!path.to_string_lossy().contains("int8"), path.clone()));
    let path = paths.into_iter().next().with_context(|| format!("Missing {}*{suffix} in {}", prefixes.join(" or "), dir.display()))?;
    path.to_str().map(str::to_owned).context("Model path must be valid Unicode")
}

#[cfg(feature = "native-stt")]
pub(crate) fn float_samples(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|value| f32::from(*value) / 32768.0).collect()
}

#[cfg(feature = "native-stt")]
pub(crate) enum Decode { Audio(Vec<i16>, u64), End }

#[cfg(feature = "native-stt")]
pub(crate) struct LocalSession {
    pub input: mpsc::UnboundedSender<Decode>,
    pub output: mpsc::UnboundedReceiver<Result<SttEvent>>,
}

#[cfg(feature = "native-stt")]
impl LocalSession {
    pub fn start(mut decode: impl FnMut(Decode, &mpsc::UnboundedSender<Result<SttEvent>>) -> Result<()> + Send + 'static) -> Self {
        let (input, mut pending) = mpsc::unbounded_channel();
        let (out, output) = mpsc::unbounded_channel();
        tokio::task::spawn_blocking(move || {
            while let Some(command) = pending.blocking_recv() {
                let finished = matches!(command, Decode::End);
                if let Err(error) = decode(command, &out) {
                    let _ = out.send(Err(error));
                    break;
                }
                if finished { break; }
            }
        });
        Self { input, output }
    }
}

#[cfg(feature = "native-stt")]
#[async_trait]
impl SttSession for LocalSession {
    async fn send_audio(&mut self, pcm: &[i16], at_sample: u64) -> Result<()> {
        self.input.send(Decode::Audio(pcm.to_vec(), at_sample)).map_err(|_| anyhow!("Local decoder stopped"))
    }

    async fn next_event(&mut self) -> Result<Option<SttEvent>> {
        self.output.recv().await.transpose()
    }

    async fn finish(&mut self) -> Result<()> {
        self.input.send(Decode::End).map_err(|_| anyhow!("Local decoder stopped"))
    }
}

const SCRIPT: [(u64, u64, usize, &str); 5] = [
    (0, 3000, 0, "Let's agree on the launch plan for the April pilot."),
    (3100, 6400, 1, "We will invite ten teams Thursday and keep pilot pricing flat."),
    (6600, 9900, 0, "I'll draft the feedback form by Thursday morning."),
    (10100, 13900, 1, "I'll send the invites and onboarding checklist by Wednesday."),
    (14200, 17700, 0, "We'll review activation and feedback on Monday."),
];

struct MockProvider;

struct MockSession {
    index: usize,
    now: u64,
    last_text: String,
    queue: VecDeque<SttEvent>,
    done: bool,
}

#[async_trait]
impl SttProvider for MockProvider {
    fn name(&self) -> &'static str { "mock" }

    async fn start(&self, _: SttConfig) -> Result<Box<dyn SttSession>> {
        Ok(Box::new(MockSession { index: 0, now: 0, last_text: String::new(), queue: VecDeque::new(), done: false }))
    }
}

impl MockSession {
    fn emit(&mut self, final_row: bool) {
        let (start, stop, speaker, text) = SCRIPT[self.index];
        let words = text.split_whitespace().collect::<Vec<_>>();
        let count = (words.len() as u64 * (self.now.saturating_sub(start)) / (stop - start)).max(1) as usize;
        let text = words[..count.min(words.len())].join(" ");
        if !final_row && self.last_text == text { return; }
        self.last_text = text.clone();
        self.queue.push_back(SttEvent {
            id: self.index.to_string(), speaker, start_ms: start, end_ms: self.now.min(stop),
            text, language: Some("en".into()), is_final: final_row,
        });
        if final_row {
            self.index += 1;
            self.last_text.clear();
        }
    }
}

#[async_trait]
impl SttSession for MockSession {
    async fn send_audio(&mut self, pcm: &[i16], at_sample: u64) -> Result<()> {
        self.now = milliseconds(at_sample + pcm.len() as u64);
        while self.index < SCRIPT.len() && self.now >= SCRIPT[self.index].1 {
            self.emit(true);
        }
        if self.index < SCRIPT.len() && self.now > SCRIPT[self.index].0 {
            self.emit(false);
        }
        Ok(())
    }

    async fn next_event(&mut self) -> Result<Option<SttEvent>> {
        match self.queue.pop_front() {
            Some(event) => Ok(Some(event)),
            None if self.done => Ok(None),
            None => std::future::pending().await,
        }
    }

    async fn finish(&mut self) -> Result<()> {
        if self.index < SCRIPT.len() && !self.last_text.is_empty() {
            self.emit(true);
        }
        self.done = true;
        Ok(())
    }
}
