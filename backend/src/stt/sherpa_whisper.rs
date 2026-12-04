use super::{float_samples, model, Decode, LocalSession, SttConfig, SttEvent, SttProvider, SttSession};
use crate::models::{milliseconds, Lang, RATE};
use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineWhisperModelConfig, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};
use std::{path::Path, sync::Arc};
use tokio::sync::mpsc;
use unicode_segmentation::UnicodeSegmentation;

const WINDOW: usize = 3 * RATE as usize;
const STEP: usize = 2 * RATE as usize;

pub struct SherpaWhisperProvider {
    model: Arc<OfflineRecognizer>,
    vad: VadModelConfig,
}

impl SherpaWhisperProvider {
    pub fn load(directory: &Path, vad: &Path) -> Result<Self> {
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.whisper = OfflineWhisperModelConfig {
            encoder: Some(model(directory, &["base-encoder", "tiny-encoder", "encoder", "small-encoder"], ".onnx")?),
            decoder: Some(model(directory, &["base-decoder", "tiny-decoder", "decoder", "small-decoder"], ".onnx")?),
            task: Some("transcribe".into()),
            ..Default::default()
        };
        config.model_config.tokens = Some(model(directory, &["base-tokens", "tiny-tokens", "tokens", "small-tokens"], ".txt")?);
        config.model_config.num_threads = 2;
        let model = OfflineRecognizer::create(&config).context("Could not load the multilingual Whisper model")?;
        ensure!(vad.is_file(), "Download the Silero voice activity model or set SHERPA_VAD_MODEL");
        let vad = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(vad.to_str().context("Silero path must be valid Unicode")?.into()),
                threshold: 0.45, min_silence_duration: 0.35, min_speech_duration: 0.12,
                window_size: 512, max_speech_duration: 15.0,
            },
            sample_rate: RATE as i32, num_threads: 1, provider: Some("cpu".into()),
            ..Default::default()
        };
        Ok(Self { model: Arc::new(model), vad })
    }

    pub fn warmup(&self) -> Result<()> {
        let silence = [0.0; RATE as usize];
        let vad = VoiceActivityDetector::create(&self.vad, 15.0).context("Could not load the Silero voice activity model")?;
        vad.accept_waveform(&silence);
        let stream = self.model.create_stream();
        stream.accept_waveform(RATE as i32, &silence);
        self.model.decode(&stream);
        stream.get_result().context("Whisper did not return a warmup result")?;
        Ok(())
    }
}

fn without_overlap(previous: &str, current: &str) -> String {
    let old: Vec<_> = previous.unicode_words().map(str::to_lowercase).collect();
    let new: Vec<_> = current.unicode_word_indices().collect();
    let overlap = (1..=old.len().min(new.len()).min(12)).rev().find(|&count| {
        old[old.len() - count..].iter().zip(&new[..count]).all(|(left, (_, right))| *left == right.to_lowercase())
    }).unwrap_or(0);
    if overlap == 0 { current.trim().to_owned() }
    else if let Some((index, _)) = new.get(overlap) { current[*index..].trim().to_owned() }
    else { String::new() }
}

struct Decoder {
    model: Arc<OfflineRecognizer>,
    vad: VoiceActivityDetector,
    language: Lang,
    samples: Vec<f32>,
    start: u64,
    last_voice: Option<u64>,
    previous: String,
    pending: Option<SttEvent>,
    processed_until: u64,
}

impl Decoder {
    fn finalize(&mut self, output: &mpsc::UnboundedSender<Result<SttEvent>>) {
        if let Some(mut row) = self.pending.take() {
            row.is_final = true;
            let _ = output.send(Ok(row));
        }
    }

    fn window(&mut self, count: usize, output: &mpsc::UnboundedSender<Result<SttEvent>>) -> Result<()> {
        self.finalize(output);
        let end = self.start + count as u64;
        if !self.last_voice.is_some_and(|voice| voice >= self.start) {
            self.previous.clear();
            self.processed_until = end;
            return Ok(());
        }
        let stream = self.model.create_stream();
        if !matches!(self.language, Lang::Auto) {
            stream.set_option("language", self.language.code());
        }
        stream.accept_waveform(RATE as i32, &self.samples[..count]);
        self.model.decode(&stream);
        let result = stream.get_result().context("Whisper decode returned no result")?;
        let text = without_overlap(&self.previous, &result.text);
        let start = if self.previous.is_empty() { self.start } else { self.processed_until.max(self.start).min(end) };
        self.previous = result.text;
        self.processed_until = end;
        if text.is_empty() { return Ok(()); }
        let language = result.lang.trim_matches(|c: char| matches!(c, '<' | '>' | '|')).to_string();
        let row = SttEvent {
            id: self.start.to_string(), speaker: 0, start_ms: milliseconds(start), end_ms: milliseconds(end), text,
            language: (!language.is_empty()).then_some(language), is_final: false,
        };
        let _ = output.send(Ok(row.clone()));
        self.pending = Some(row);
        Ok(())
    }
}

#[async_trait]
impl SttProvider for SherpaWhisperProvider {
    fn name(&self) -> &'static str { "sherpa-whisper" }

    async fn start(&self, config: SttConfig) -> Result<Box<dyn SttSession>> {
        let model = self.model.clone();
        let vad_config = self.vad.clone();
        let vad = tokio::task::spawn_blocking(move || VoiceActivityDetector::create(&vad_config, 15.0))
            .await?.context("Could not create a Silero voice activity session")?;
        let mut decoder = Decoder {
            model, vad, language: config.language, samples: Vec::with_capacity(WINDOW),
            start: config.offset_samples, last_voice: None, previous: String::new(), pending: None,
            processed_until: config.offset_samples,
        };
        Ok(Box::new(LocalSession::start(move |command, output| {
            match command {
                Decode::Audio(pcm, at) => {
                    let floats = float_samples(&pcm);
                    decoder.vad.accept_waveform(&floats);
                    if decoder.vad.detected() || !decoder.vad.is_empty() {
                        decoder.last_voice = Some(at + floats.len() as u64);
                    }
                    while !decoder.vad.is_empty() { decoder.vad.pop(); }
                    decoder.samples.extend_from_slice(&floats);
                    while decoder.samples.len() >= WINDOW {
                        decoder.window(WINDOW, output)?;
                        decoder.samples.drain(..STEP);
                        decoder.start += STEP as u64;
                    }
                }
                Decode::End => {
                    decoder.vad.flush();
                    if !decoder.vad.is_empty() {
                        decoder.last_voice = Some(decoder.start + decoder.samples.len() as u64);
                    }
                    let count = decoder.samples.len();
                    if count > 0 && decoder.start + count as u64 > decoder.processed_until {
                        decoder.window(count, output)?;
                    }
                    decoder.finalize(output);
                }
            }
            Ok(())
        })))
    }
}
