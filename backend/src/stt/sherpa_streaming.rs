use super::{float_samples, model, Decode, LocalSession, SttConfig, SttEvent, SttProvider, SttSession};
use crate::models::{milliseconds, RATE};
use anyhow::{Context, Result};
use async_trait::async_trait;
use sherpa_onnx::{
    OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, OnlineTransducerModelConfig,
    SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig, SpeakerEmbeddingManager,
};
use std::{path::Path, sync::Arc};

pub struct SherpaStreamingProvider {
    model: Arc<OnlineRecognizer>,
    embedding: Option<Arc<SpeakerEmbeddingExtractor>>,
}

impl SherpaStreamingProvider {
    pub fn load(directory: &Path, speaker_model: &Path) -> Result<Self> {
        let mut config = OnlineRecognizerConfig::default();
        config.model_config.transducer = OnlineTransducerModelConfig {
            encoder: Some(model(directory, &["encoder"], ".onnx")?),
            decoder: Some(model(directory, &["decoder"], ".onnx")?),
            joiner: Some(model(directory, &["joiner"], ".onnx")?),
        };
        config.model_config.tokens = Some(model(directory, &["tokens"], ".txt")?);
        config.model_config.model_type = Some("zipformer2".into());
        config.model_config.num_threads = 2;
        config.enable_endpoint = true;
        config.rule1_min_trailing_silence = 2.4;
        config.rule2_min_trailing_silence = 0.7;
        config.rule3_min_utterance_length = 18.0;
        let model = OnlineRecognizer::create(&config).context("Could not load the English Zipformer transducer")?;
        let embedding = speaker_model.to_str().filter(|_| speaker_model.is_file()).and_then(|path| {
            SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig { model: Some(path.into()), ..Default::default() })
        });
        if embedding.is_none() {
            tracing::warn!("Speaker embedding model unavailable; English sessions will use one speaker label");
        }
        Ok(Self { model: Arc::new(model), embedding: embedding.map(Arc::new) })
    }

    pub fn warmup(&self) -> Result<()> {
        let stream = self.model.create_stream();
        stream.accept_waveform(RATE as i32, &[0.0; RATE as usize]);
        stream.input_finished();
        while self.model.is_ready(&stream) { self.model.decode(&stream); }
        self.model.get_result(&stream).context("English model did not return a warmup result")?;
        Ok(())
    }
}

struct Decoder {
    model: Arc<OnlineRecognizer>,
    stream: OnlineStream,
    cluster: Option<(Arc<SpeakerEmbeddingExtractor>, SpeakerEmbeddingManager)>,
    segment_audio: Vec<f32>,
    segment_start: u64,
    end: u64,
    utterance: u64,
    current_text: String,
    speaker: usize,
}

impl Decoder {
    fn identify(&self) -> usize {
        let Some((extractor, manager)) = &self.cluster else { return 0 };
        let Some(stream) = extractor.create_stream() else { return self.speaker };
        if self.segment_audio.len() < RATE as usize / 2 { return self.speaker; }
        stream.accept_waveform(RATE as i32, &self.segment_audio);
        stream.input_finished();
        if !extractor.is_ready(&stream) { return self.speaker; }
        let Some(embedding) = extractor.compute(&stream) else { return self.speaker };
        if let Some(name) = manager.search(&embedding, 0.55) {
            return name.parse().unwrap_or(self.speaker);
        }
        let id = manager.num_speakers().max(0) as usize;
        if manager.add(&id.to_string(), &embedding) { id } else { self.speaker }
    }

    fn event(&mut self, finishing: bool) -> Option<SttEvent> {
        while self.model.is_ready(&self.stream) { self.model.decode(&self.stream); }
        let result = self.model.get_result(&self.stream);
        let endpoint = finishing || self.model.is_endpoint(&self.stream);
        let text = result.as_ref().map(|row| row.text.trim()).filter(|text| !text.is_empty())
            .unwrap_or(&self.current_text).to_owned();
        let row = if text.is_empty() || !endpoint && text == self.current_text {
            None
        } else {
            if endpoint { self.speaker = self.identify(); }
            let offset_ms = milliseconds(self.segment_start);
            let start_ms = result.and_then(|row| row.timestamps.and_then(|points| points.first().copied()))
                .filter(|time| time.is_finite() && *time >= 0.0)
                .map(|time| offset_ms + (time * 1000.0) as u64)
                .unwrap_or(offset_ms).min(milliseconds(self.end));
            Some(SttEvent {
                id: self.utterance.to_string(), speaker: self.speaker, start_ms, end_ms: milliseconds(self.end),
                text: text.clone(), language: Some("en".into()), is_final: endpoint,
            })
        };
        if endpoint {
            self.model.reset(&self.stream);
            self.segment_start = self.end;
            self.segment_audio.clear();
            self.current_text.clear();
            self.utterance += 1;
        } else {
            self.current_text = text;
        }
        row
    }
}

#[async_trait]
impl SttProvider for SherpaStreamingProvider {
    fn name(&self) -> &'static str { "sherpa-streaming" }

    async fn start(&self, config: SttConfig) -> Result<Box<dyn SttSession>> {
        let cluster = self.embedding.as_ref().and_then(|extractor| {
            SpeakerEmbeddingManager::create(extractor.dim()).map(|manager| (extractor.clone(), manager))
        });
        let mut decoder = Decoder {
            model: self.model.clone(), stream: self.model.create_stream(), cluster, segment_audio: Vec::new(),
            segment_start: config.offset_samples, end: config.offset_samples, utterance: 0,
            current_text: String::new(), speaker: 0,
        };
        Ok(Box::new(LocalSession::start(move |command, output| {
            let finishing = match command {
                Decode::Audio(samples, at) => {
                    decoder.end = at + samples.len() as u64;
                    let pcm = float_samples(&samples);
                    decoder.stream.accept_waveform(RATE as i32, &pcm);
                    if decoder.segment_audio.len() < 12 * RATE as usize {
                        decoder.segment_audio.extend_from_slice(&pcm);
                    }
                    false
                }
                Decode::End => {
                    decoder.stream.accept_waveform(RATE as i32, &[0.0; 6400]);
                    decoder.stream.input_finished();
                    true
                }
            };
            if let Some(event) = decoder.event(finishing) { let _ = output.send(Ok(event)); }
            Ok(())
        })))
    }
}
