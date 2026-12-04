use anyhow::{bail, ensure, Context, Result};
use hound::{SampleFormat, WavReader};
use recap_backend::{
    config::{self, Sarvam},
    models::{milliseconds, Lang, RATE},
    stt::{sarvam::SarvamProvider, SttConfig, SttEvent, SttProvider},
};
use std::{path::Path, time::Duration};
use tokio::time::{self, Instant};

fn read_audio(path: &Path) -> Result<Vec<i16>> {
    let mut reader = WavReader::open(path).context("Could not open the WAV file")?;
    let format = reader.spec();
    ensure!(format.channels > 0 && format.sample_rate > 0, "Invalid WAV format");
    let floats = match format.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect::<std::result::Result<Vec<_>, _>>()?,
        SampleFormat::Int => {
            let full_scale = 2_f32.powi(i32::from(format.bits_per_sample) - 1);
            reader.samples::<i32>().map(|value| value.map(|sample| sample as f32 / full_scale))
                .collect::<std::result::Result<Vec<_>, _>>()?
        }
    };
    let channels = format.channels as usize;
    let mono = floats.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect::<Vec<_>>();
    ensure!(!mono.is_empty(), "The WAV file contains no audio");
    let ratio = f64::from(format.sample_rate) / RATE as f64;
    let output_size = (mono.len() as f64 / ratio).round() as usize;
    let out = (0..output_size).map(|index| {
        let position = index as f64 * ratio;
        let at = (position as usize).min(mono.len() - 1);
        let next = (at + 1).min(mono.len() - 1);
        let sample = mono[at] + (mono[next] - mono[at]) * position.fract() as f32;
        (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
    }).collect();
    Ok(out)
}

fn record(row: SttEvent, began: Instant, lags: &mut Vec<f64>) {
    if !row.is_final {
        let lag = (began.elapsed().as_secs_f64() * 1000.0 - row.end_ms as f64).max(0.0);
        lags.push(lag);
        println!("partial {} audio_end={} ms lag={:.1} ms", row.id, row.end_ms, lag);
    }
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        bail!("Usage: latency_test <sarvam|streaming|whisper> <auto|en|hi|es|fr|de> <file.wav>");
    }
    config::load_env()?;
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(benchmark(args))
}

async fn benchmark(args: Vec<String>) -> Result<()> {
    let language: Lang = serde_json::from_value(serde_json::Value::String(args[1].clone())).context("Unsupported language")?;
    let pcm = read_audio(Path::new(&args[2]))?;
    let provider: Box<dyn SttProvider> = match args[0].as_str() {
        "sarvam" => {
            ensure!(matches!(language, Lang::Auto | Lang::Hi), "Use auto or hi with the Sarvam provider");
            Box::new(SarvamProvider(Sarvam::from_env()?))
        }
        #[cfg(feature = "native-stt")]
        "streaming" => {
            ensure!(matches!(language, Lang::En), "The streaming Sherpa model supports English");
            let paths = config::Models::from_env();
            let provider = recap_backend::stt::sherpa_streaming::SherpaStreamingProvider::load(&paths.streaming, &paths.speaker)?;
            provider.warmup()?;
            Box::new(provider)
        }
        #[cfg(feature = "native-stt")]
        "whisper" => {
            let paths = config::Models::from_env();
            let provider = recap_backend::stt::sherpa_whisper::SherpaWhisperProvider::load(&paths.whisper, &paths.vad)?;
            provider.warmup()?;
            Box::new(provider)
        }
        #[cfg(not(feature = "native-stt"))]
        "streaming" | "whisper" => bail!("Build with native-stt enabled to measure a Sherpa provider"),
        _ => bail!("Unknown provider"),
    };
    let mut provider = time::timeout(Duration::from_secs(10), provider.start(SttConfig { language, offset_samples: 0 })).await??;
    let mut lags = Vec::new();
    let mut at = 0;
    let began = Instant::now();
    while at < pcm.len() {
        let next = (at + 1600).min(pcm.len());
        let send_at = began + Duration::from_millis(milliseconds(next as u64));
        tokio::select! {
            _ = time::sleep_until(send_at) => {
                time::timeout(Duration::from_secs(10), provider.send_audio(&pcm[at..next], at as u64)).await??;
                at = next;
            }
            row = provider.next_event() => {
                let row = row?.context("Provider closed before the WAV completed")?;
                record(row, began, &mut lags);
            }
        }
    }
    time::timeout(Duration::from_secs(10), provider.finish()).await??;
    time::timeout(Duration::from_secs(30), async {
        while let Some(row) = provider.next_event().await? { record(row, began, &mut lags); }
        Ok::<_, anyhow::Error>(())
    }).await.context("Provider did not finish in 30 seconds")??;
    if lags.is_empty() { bail!("No interim transcript was received; no latency percentiles can be computed"); }
    lags.sort_by(f64::total_cmp);
    let percentile = |pct: usize| lags[(lags.len() * pct).div_ceil(100) - 1];
    println!("samples={} p50={:.1} ms p95={:.1} ms", lags.len(), percentile(50), percentile(95));
    Ok(())
}
