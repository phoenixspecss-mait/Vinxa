use crate::models::Source;
use futures::channel::oneshot;
use gloo_timers::future::TimeoutFuture;
use js_sys::{Array, ArrayBuffer, Reflect, Uint8Array};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AnalyserNode, AudioContext, AudioWorkletNode, Blob, BlobEvent, BlobPropertyBag,
    DisplayMediaStreamConstraints, Event, MediaRecorder, MediaRecorderOptions, MediaStream,
    MediaStreamConstraints, MediaStreamTrack, MessageEvent, Url,
};

struct Streams(Vec<MediaStream>);

impl Drop for Streams {
    fn drop(&mut self) {
        for stream in &self.0 {
            for track in stream.get_tracks().iter().filter_map(|track| track.dyn_into::<MediaStreamTrack>().ok()) {
                track.stop();
            }
        }
    }
}

#[derive(Clone)]
pub struct AudioBackup {
    pub url: String,
    pub filename: &'static str,
}

struct Context(AudioContext);

impl Drop for Context {
    fn drop(&mut self) {
        let _ = self.0.close();
    }
}

pub struct Capture {
    _streams: Streams,
    _context: Context,
    worklet: AudioWorkletNode,
    analyser: AnalyserNode,
    recorder: MediaRecorder,
    chunks: Rc<RefCell<Vec<Blob>>>,
    _pcm: Closure<dyn FnMut(MessageEvent)>,
    _chunk: Closure<dyn FnMut(BlobEvent)>,
    ended_tracks: Vec<MediaStreamTrack>,
    _ended: Closure<dyn FnMut(Event)>,
    flushed: Rc<RefCell<Option<oneshot::Sender<()>>>>,
    mix_nodes: Vec<web_sys::AudioNode>,
}

fn message(error: JsValue, source: Source) -> String {
    let name = Reflect::get(&error, &JsValue::from_str("name")).ok().and_then(|name| name.as_string());
    match (name.as_deref(), source) {
        (Some("NotAllowedError" | "PermissionDeniedError"), Source::Mic) => "Microphone access was denied. Allow microphone access in the browser and try again.".into(),
        (Some("NotAllowedError" | "AbortError"), Source::Tab) => "Tab sharing was cancelled or blocked. Choose a tab and enable its audio when you try again.".into(),
        (Some("NotFoundError"), Source::Mic) => "No microphone was found. Connect one and try again.".into(),
        (Some("NotReadableError"), _) => "The input is unavailable. Check your system permissions and try again.".into(),
        _ => Reflect::get(&error, &JsValue::from_str("message")).ok().and_then(|value| value.as_string())
            .or_else(|| error.as_string()).unwrap_or_else(|| "The browser could not start audio capture.".into()),
    }
}

fn is_function(object: &JsValue, name: &str) -> bool {
    Reflect::get(object, &JsValue::from_str(name)).is_ok_and(|value| value.is_function())
}

async fn microphone(devices: &web_sys::MediaDevices) -> Result<MediaStream, JsValue> {
    let constraints = MediaStreamConstraints::new();
    constraints.set_audio(&JsValue::TRUE);
    JsFuture::from(devices.get_user_media_with_constraints(&constraints)?).await?.dyn_into()
}

async fn meeting_tab(devices: &web_sys::MediaDevices) -> Result<MediaStream, JsValue> {
    let constraints = DisplayMediaStreamConstraints::new();
    constraints.set_audio(&JsValue::TRUE);
    constraints.set_video(&JsValue::TRUE);
    let stream: MediaStream = JsFuture::from(devices.get_display_media_with_constraints(&constraints)?).await?.dyn_into()?;
    for track in stream.get_video_tracks().iter().filter_map(|track| track.dyn_into::<MediaStreamTrack>().ok()) {
        track.stop();
        stream.remove_track(&track);
    }
    if stream.get_audio_tracks().length() == 0 {
        return Err(JsValue::from_str("The shared tab did not include audio. Share a Chrome or Edge tab and tick Also share tab audio."));
    }
    Ok(stream)
}

impl Capture {
    pub async fn start(
        source: Source,
        mix_microphone: bool,
        is_current: impl Fn() -> bool,
        pcm: impl FnMut(Vec<u8>) + 'static,
        ended: impl FnMut(Event) + 'static,
    ) -> Result<Self, String> {
        let devices = leptos::window().navigator().media_devices()
            .map_err(|_| "Audio capture is unavailable here. Open the live site in a browser that supports recording.".to_owned())?;
        let method = if source == Source::Tab { "getDisplayMedia" } else { "getUserMedia" };
        if !is_function(devices.as_ref(), method) {
            return Err(if source == Source::Tab {
                "This browser cannot share tab audio. Use desktop Chrome or Edge, or choose Microphone."
            } else {
                "This browser cannot access a microphone on this page."
            }.into());
        }
        let window = leptos::window();
        if ["AudioContext", "AudioWorkletNode", "MediaRecorder"].iter().any(|name| !is_function(window.as_ref(), name)) {
            return Err("Audio recording is unavailable in this browser. Try an updated browser or the sample meeting.".into());
        }
        Self::open(devices, source, mix_microphone, is_current, pcm, ended).await.map_err(|error| message(error, source))
    }

    async fn open(
        devices: web_sys::MediaDevices,
        source: Source,
        mix_microphone: bool,
        is_current: impl Fn() -> bool,
        mut pcm: impl FnMut(Vec<u8>) + 'static,
        ended: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let context = Context(AudioContext::new()?);
        let resume = context.0.resume()?;
        let primary = match source {
            Source::Mic => microphone(&devices).await?,
            Source::Tab => meeting_tab(&devices).await?,
        };
        let ended_tracks = primary.get_audio_tracks().iter().filter_map(|track| track.dyn_into::<MediaStreamTrack>().ok()).collect::<Vec<_>>();
        let mut streams = Streams(vec![primary]);
        if !is_current() {
            return Err(JsValue::from_str("Recording was cancelled."));
        }
        if source == Source::Tab && mix_microphone {
            streams.0.push(microphone(&devices).await?);
            if !is_current() {
                return Err(JsValue::from_str("Recording was cancelled."));
            }
        }
        JsFuture::from(resume).await?;
        let worklet_api: web_sys::Worklet = context.0.audio_worklet()?.unchecked_into();
        JsFuture::from(worklet_api.add_module("/audio-worklet.js")?).await?;
        let worklet = AudioWorkletNode::new(&context.0, "recap-pcm")?;
        let analyser = context.0.create_analyser()?;
        analyser.set_fft_size(256);
        let mix = context.0.create_gain()?;
        mix.gain().set_value(if streams.0.len() > 1 { 0.55 } else { 1.0 });
        let mut mix_nodes = vec![mix.clone().unchecked_into()];
        for stream in &streams.0 {
            let input = context.0.create_media_stream_source(stream)?;
            input.connect_with_audio_node(&mix)?;
            mix_nodes.push(input.unchecked_into());
        }

        let archive = context.0.create_media_stream_destination()?;
        let mute = context.0.create_gain()?;
        mute.gain().set_value(0.0);
        mix.connect_with_audio_node(&archive)?;
        mix.connect_with_audio_node(&analyser)?;
        analyser.connect_with_audio_node(&worklet)?;
        worklet.connect_with_audio_node(&mute)?;
        mute.connect_with_audio_node(&context.0.destination())?;
        mix_nodes.push(mute.unchecked_into());
        mix_nodes.push(archive.clone().unchecked_into());

        let options = MediaRecorderOptions::new();
        if MediaRecorder::is_type_supported("audio/webm;codecs=opus") {
            options.set_mime_type("audio/webm;codecs=opus");
        }
        let recorder = MediaRecorder::new_with_media_stream_and_media_recorder_options(&archive.stream(), &options)?;
        let chunks = Rc::new(RefCell::new(Vec::new()));
        let collected = chunks.clone();
        let on_chunk = Closure::<dyn FnMut(BlobEvent)>::new(move |event: BlobEvent| {
            if let Some(blob) = event.data() {
                if blob.size() > 0.0 {
                    collected.borrow_mut().push(blob);
                }
            }
        });
        recorder.set_ondataavailable(Some(on_chunk.as_ref().unchecked_ref()));

        let flushed = Rc::new(RefCell::new(None::<oneshot::Sender<()>>));
        let finish_tx = flushed.clone();
        let on_pcm = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            if data.as_string().as_deref() == Some("flushed") {
                if let Some(sender) = finish_tx.borrow_mut().take() {
                    let _ = sender.send(());
                }
            } else if data.is_instance_of::<ArrayBuffer>() {
                pcm(Uint8Array::new(&data).to_vec());
            }
        });
        worklet.port()?.set_onmessage(Some(on_pcm.as_ref().unchecked_ref()));

        let ended = Closure::<dyn FnMut(Event)>::new(ended);
        let capture = Self {
            _streams: streams, _context: context, worklet, analyser, recorder, chunks,
            _pcm: on_pcm, _chunk: on_chunk, ended_tracks, _ended: ended, flushed, mix_nodes,
        };
        for track in &capture.ended_tracks {
            track.add_event_listener_with_callback("ended", capture._ended.as_ref().unchecked_ref())?;
        }
        capture.recorder.start_with_time_slice(1000)?;
        Ok(capture)
    }

    pub fn analyser(&self) -> AnalyserNode {
        self.analyser.clone()
    }

    pub fn pause(&self, paused: bool) {
        if let Ok(port) = self.worklet.port() {
            let _ = port.post_message(&JsValue::from_str(if paused { "pause" } else { "resume" }));
        }
        if paused {
            let _ = self.recorder.pause();
        } else {
            let _ = self.recorder.resume();
        }
    }

    pub async fn finish(self) -> Option<AudioBackup> {
        if let Ok(port) = self.worklet.port() {
            let (sender, done) = oneshot::channel();
            *self.flushed.borrow_mut() = Some(sender);
            if port.post_message(&JsValue::from_str("flush")).is_ok() {
                futures::pin_mut!(done);
                let delay = TimeoutFuture::new(300);
                futures::pin_mut!(delay);
                let _ = futures::future::select(done, delay).await;
            }
        }
        let (sender, done) = oneshot::channel();
        let mut sender = Some(sender);
        let on_stop = Closure::<dyn FnMut(Event)>::new(move |_| {
            if let Some(sender) = sender.take() {
                let _ = sender.send(());
            }
        });
        self.recorder.set_onstop(Some(on_stop.as_ref().unchecked_ref()));
        if self.recorder.stop().is_ok() {
            futures::pin_mut!(done);
            let delay = TimeoutFuture::new(1000);
            futures::pin_mut!(delay);
            let _ = futures::future::select(done, delay).await;
        }
        self.recorder.set_onstop(None);
        let parts = Array::new();
        for blob in self.chunks.borrow().iter() {
            parts.push(blob.as_ref());
        }
        if parts.length() == 0 {
            return None;
        }
        let mime_type = self.recorder.mime_type();
        let filename = match mime_type.split(';').next().unwrap_or_default() {
            "audio/mp4" | "video/mp4" => "recap-recording.m4a",
            "audio/ogg" | "video/ogg" => "recap-recording.ogg",
            "audio/webm" | "video/webm" => "recap-recording.webm",
            _ => "recap-recording",
        };
        let options = BlobPropertyBag::new();
        options.set_type(&mime_type);
        let blob = Blob::new_with_blob_sequence_and_options(&parts, &options).ok()?;
        let url = Url::create_object_url_with_blob(&blob).ok()?;
        Some(AudioBackup { url, filename })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        for track in &self.ended_tracks {
            let _ = track.remove_event_listener_with_callback("ended", self._ended.as_ref().unchecked_ref());
        }
        for node in &self.mix_nodes {
            let _ = node.disconnect();
        }
        if let Ok(port) = self.worklet.port() {
            port.set_onmessage(None);
            port.close();
        }
        self.recorder.set_ondataavailable(None);
        let _ = self.recorder.stop();
    }
}
