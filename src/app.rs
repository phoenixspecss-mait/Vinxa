use crate::api;
use crate::auth::{self, RequireAccount};
use crate::audio::{AudioBackup, Capture};
use crate::components::{chrome::{Chrome, Toast}, copilot::PresenceControls, intro::IntroSection, notes::NotesSection, recorder::RecorderSection};
use crate::dashboard::DashboardContent;
use crate::models::{self, Highlight, Meeting, Notes, RecorderState, Source, Utterance, SCRIPT};
use crate::robot::{self, RobotCanvas};
use crate::ws::{ServerEvent, Socket};
use gloo_timers::{callback::Interval, future::TimeoutFuture};
use leptos::*;
use leptos_router::{use_params_map, use_query_map, Redirect, Route, Router, Routes};
use std::{collections::HashMap, time::Duration};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AnalyserNode, IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, ScrollBehavior, ScrollIntoViewOptions};

#[derive(Clone, Copy)]
pub struct Studio {
    pub state: RwSignal<RecorderState>,
    pub source: RwSignal<Source>,
    pub mix: RwSignal<bool>,
    pub language: RwSignal<String>,
    pub demo: RwSignal<bool>,
    pub finals: RwSignal<Vec<Utterance>>,
    pub partials: RwSignal<HashMap<String, Utterance>>,
    pub speakers: RwSignal<HashMap<usize, String>>,
    pub highlights: RwSignal<Vec<Highlight>>,
    pub elapsed: RwSignal<u64>,
    pub lag: RwSignal<u32>,
    pub online: RwSignal<bool>,
    pub step: RwSignal<usize>,
    pub meeting: RwSignal<Option<Meeting>>,
    pub analyser: RwSignal<Option<AnalyserNode>>,
    pub backup: RwSignal<Option<AudioBackup>>,
    pub retry_meeting: RwSignal<Option<String>>,
    pub retrying_notes: RwSignal<bool>,
    pub toast: RwSignal<String>,
    socket: StoredValue<Option<Socket>>,
    capture: StoredValue<Option<Capture>>,
    total: StoredValue<u64>,
    started: StoredValue<Option<f64>>,
    session: StoredValue<String>,
    processing_at: StoredValue<f64>,
    replay_timer: StoredValue<Option<Interval>>,
}

impl Studio {
    fn new(toast: RwSignal<String>, sample: bool) -> Self {
        Self {
            state: create_rw_signal(RecorderState::Idle),
            source: create_rw_signal(Source::Mic),
            mix: create_rw_signal(false),
            language: create_rw_signal("auto".into()),
            demo: create_rw_signal(sample),
            finals: create_rw_signal(Vec::new()),
            partials: create_rw_signal(HashMap::new()),
            speakers: create_rw_signal(HashMap::new()),
            highlights: create_rw_signal(Vec::new()),
            elapsed: create_rw_signal(0),
            lag: create_rw_signal(0),
            online: create_rw_signal(true),
            step: create_rw_signal(0),
            meeting: create_rw_signal(None),
            analyser: create_rw_signal(None),
            backup: create_rw_signal(None),
            retry_meeting: create_rw_signal(None),
            retrying_notes: create_rw_signal(false),
            toast,
            socket: store_value(None),
            capture: store_value(None),
            total: store_value(0),
            started: store_value(None),
            session: store_value(String::new()),
            processing_at: store_value(0.0),
            replay_timer: store_value(None),
        }
    }

    fn current_elapsed(self) -> u64 {
        self.total.get_value()
            + self.started.get_value().map_or(0, |start| (js_sys::Date::now() - start).max(0.0) as u64)
    }

    fn freeze_clock(self) {
        let elapsed = self.current_elapsed();
        self.total.set_value(elapsed);
        self.started.set_value(None);
        self.elapsed.set(elapsed);
    }

    pub fn start(self, demo: bool) {
        if !matches!(self.state.get_untracked(), RecorderState::Idle | RecorderState::Ready | RecorderState::Error(_)) {
            return;
        }
        self.retry_meeting.set(None);
        self.retrying_notes.set(false);
        self.demo.set(demo);
        self.finals.set(Vec::new());
        self.partials.set(HashMap::new());
        self.highlights.set(Vec::new());
        self.speakers.set(HashMap::new());
        self.elapsed.set(0);
        self.lag.set(if demo { 840 } else { 0 });
        self.total.set_value(0);
        self.started.set_value(None);
        self.step.set(0);
        self.online.set(true);
        let session = if demo { format!("demo-{}", models::unique_id()) } else { models::unique_id() };
        self.session.set_value(session.clone());
        self.socket.update_value(|active| {
            if let Some(socket) = active.take() {
                socket.close();
            }
        });

        if demo {
            self.speakers.set(models::demo_meeting().speakers);
            self.started.set_value(Some(js_sys::Date::now()));
            self.state.set(RecorderState::Live);
            self.replay();
            return;
        }

        let Some(url) = api::websocket_url() else {
            self.state.set(RecorderState::Error("Live transcription is waiting for a service connection. You can try the sample meeting now.".into()));
            return;
        };
        let account = crate::auth::uid();
        if crate::auth::configured() && account.is_empty() {
            self.state.set(RecorderState::Error("Sign in to start a private recording.".into()));
            return;
        }
        self.online.set(false);
        self.state.set(RecorderState::RequestingPermission);
        let source = self.source.get_untracked();
        let mix = self.mix.get_untracked();
        let language = self.language.get_untracked();
        let staged = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Vec<u8>>::new()));
        let stream_frames = staged.clone();
        let audio_session = session.clone();
        let track_session = session.clone();
        let permission_session = session.clone();
        spawn_local(async move {
            let capture = Capture::start(
                source,
                mix,
                move || self.session.try_with_value(|active| active == &permission_session) == Some(true),
                move |bytes| {
                    if self.session.try_with_value(|active| active == &audio_session) != Some(true) {
                        return;
                    }
                    if let Some(Some(socket)) = self.socket.try_with_value(Clone::clone) {
                        socket.audio(bytes);
                    } else {
                        stream_frames.borrow_mut().push(bytes);
                    }
                },
                move |_| {
                    if self.session.try_with_value(|active| active == &track_session) == Some(true)
                        && self.state.try_get_untracked().is_some_and(|state| state.is_recording())
                    {
                        self.stop();
                    }
                },
            ).await;
            if self.session.try_with_value(|active| active == &session) != Some(true) {
                return;
            }
            match capture {
                Ok(capture) => {
                    let message_session = session.clone();
                    let connection_session = session.clone();
                    let socket = Socket::connect(url, language, source, session, account,
                        move |event| {
                            if self.session.try_with_value(|active| active == &message_session) == Some(true) {
                                self.on_event(event);
                            }
                        },
                        move |connected| {
                            if self.session.try_with_value(|active| active == &connection_session) == Some(true) {
                                let _ = self.online.try_set(connected);
                            }
                        },
                    );
                    for bytes in staged.borrow_mut().drain(..) {
                        socket.audio(bytes);
                    }
                    self.socket.set_value(Some(socket));
                    self.analyser.set(Some(capture.analyser()));
                    self.capture.set_value(Some(capture));
                    self.started.set_value(Some(js_sys::Date::now()));
                    self.state.set(RecorderState::Live);
                }
                Err(error) => self.state.set(RecorderState::Error(error)),
            }
        });
    }

    pub fn cancel_permission(self) {
        if self.state.get_untracked() == RecorderState::RequestingPermission {
            self.session.set_value(String::new());
            self.state.set(RecorderState::Idle);
        }
    }

    fn replay(self) {
        let mut index = 0;
        let timer = Interval::new(110, move || {
            if self.state.get_untracked() != RecorderState::Live || !self.demo.get_untracked() || index >= SCRIPT.len() {
                return;
            }
            let elapsed = self.current_elapsed();
            let (start, end, _, line) = SCRIPT[index];
            if elapsed < start {
                return;
            }
            if elapsed >= end {
                self.on_event(ServerEvent::Final {
                    row: models::script_row(index, line.into()),
                    lag_ms: Some(790 + ((index * 53) % 230) as u32),
                });
                index += 1;
            } else {
                let words = line.split_whitespace().collect::<Vec<_>>();
                let count = (words.len() as u64 * (elapsed - start) / (end - start)).max(1) as usize;
                let text = words[..count.min(words.len())].join(" ");
                self.on_event(ServerEvent::Partial {
                    row: models::script_row(index, text),
                    lag_ms: None,
                });
            }
        });
        self.replay_timer.update_value(|handle| *handle = Some(timer));
    }

    fn on_event(self, event: ServerEvent) {
        let Some(state) = self.state.try_get_untracked() else { return };
        match event {
            ServerEvent::Partial { row, lag_ms } => {
                if let Some(lag) = lag_ms {
                    self.lag.set(lag);
                }
                let final_exists = self.finals.with_untracked(|rows| rows.iter().any(|known| known.id == row.id));
                if final_exists {
                    return;
                }
                self.partials.update(|partials| {
                    if partials.get(&row.id) != Some(&row) {
                        partials.insert(row.id.clone(), row);
                    }
                });
            }
            ServerEvent::Final { row, lag_ms } => {
                if state.is_recording() {
                    crate::components::copilot::presence_line(&self.session.get_value(), &row.id, &row.text, row.at_ms as f64);
                }
                let inferred = self.current_elapsed().saturating_sub(row.end_ms.max(row.at_ms));
                self.lag.set(lag_ms.unwrap_or(inferred.min(99_999) as u32));
                let id = row.id.clone();
                batch(|| {
                    self.partials.update(|rows| { rows.remove(&id); });
                    self.finals.update(|rows| {
                        if let Some(current) = rows.iter_mut().find(|current| current.id == id) {
                            *current = row;
                        } else {
                            rows.push(row);
                        }
                    });
                });
            }
            ServerEvent::Notes { notes, meeting_id, title, language } => {
                if matches!(state, RecorderState::Processing | RecorderState::Error(_)) {
                    let elapsed = (js_sys::Date::now() - self.processing_at.get_value()).max(0.0) as u32;
                    if elapsed >= 1280 {
                        self.finish_notes(notes, meeting_id, title, language);
                    } else {
                        let session = self.session.get_value();
                        spawn_local(async move {
                            TimeoutFuture::new(1280 - elapsed).await;
                            if self.state.try_get_untracked() == Some(RecorderState::Processing)
                                && self.session.try_with_value(|active| active == &session) == Some(true)
                            {
                                self.finish_notes(notes, meeting_id, title, language);
                            }
                        });
                    }
                }
            }
            ServerEvent::Error { message, meeting_id } => {
                crate::components::copilot::stop_presence();
                if let Some(id) = meeting_id {
                    self.retry_meeting.set(Some(id));
                    self.socket.update_value(|socket| {
                        if let Some(socket) = socket.take() {
                            socket.close();
                        }
                    });
                }
                if state.is_recording() {
                    self.stop();
                }
                self.state.set(RecorderState::Error(message));
            }
        }
    }

    pub fn retry_notes(self) {
        let Some(id) = self.retry_meeting.get_untracked() else { return };
        if self.retrying_notes.get_untracked() { return; }
        self.retrying_notes.set(true);
        let session = self.session.get_value();
        spawn_local(async move {
            let result = api::retry_notes(&id).await;
            if self.session.try_with_value(|active| active == &session) != Some(true) { return; }
            self.retrying_notes.set(false);
            match result {
                Ok(meeting) => self.show_notes(meeting),
                Err(error) => self.state.set(RecorderState::Error(error)),
            }
        });
    }

    pub fn pause(self) {
        let resumed = match self.state.get_untracked() {
            RecorderState::Live => {
                self.freeze_clock();
                false
            }
            RecorderState::Paused => {
                self.started.set_value(Some(js_sys::Date::now()));
                true
            }
            _ => return,
        };
        self.capture.with_value(|capture| {
            if let Some(capture) = capture {
                capture.pause(!resumed);
            }
        });
        self.socket.with_value(|socket| {
            if let Some(socket) = socket {
                socket.send(serde_json::json!({ "type": "pause", "paused": !resumed }));
            }
        });
        self.state.set(if resumed { RecorderState::Live } else { RecorderState::Paused });
        if !resumed {
            robot::set_level(0.0);
        }
    }

    pub fn highlight(self, at_ms: Option<u64>) {
        if !self.state.get_untracked().is_recording() {
            return;
        }
        let now = self.current_elapsed();
        let from = now.saturating_sub(20_000);
        let mut rows = self.finals.get_untracked();
        rows.extend(self.partials.get_untracked().into_values());
        let affected = rows.into_iter()
            .filter(|row| at_ms.map_or(row.at_ms >= from, |target| row.at_ms == target))
            .map(|row| Highlight { at_ms: row.at_ms, text: row.text })
            .collect::<Vec<_>>();
        if affected.is_empty() {
            notify(self.toast, "No transcript is available to highlight yet.");
            return;
        }
        let mut new_times = Vec::new();
        self.highlights.update(|highlights| {
            for item in affected {
                if !highlights.iter().any(|old| old.at_ms == item.at_ms) {
                    new_times.push(item.at_ms);
                    highlights.push(item);
                }
            }
            highlights.sort_by_key(|item| item.at_ms);
        });
        self.socket.with_value(|socket| {
            if let Some(socket) = socket {
                for at_ms in new_times {
                    socket.send(serde_json::json!({ "type": "highlight", "at_ms": at_ms }));
                }
            }
        });
    }

    pub fn stop(self) {
        crate::components::copilot::stop_presence();
        if !self.state.get_untracked().is_recording() {
            return;
        }
        self.freeze_clock();
        self.state.set(RecorderState::Processing);
        self.processing_at.set_value(js_sys::Date::now());
        self.analyser.set(None);
        robot::set_level(0.0);
        let session = self.session.get_value();
        let demo = self.demo.get_untracked();
        if demo {
            self.replay_timer.update_value(|handle| *handle = None);
        }
        let mut capture = None;
        self.capture.update_value(|active| capture = active.take());
        let original_socket = self.socket.get_value();
        spawn_local(async move {
            if let Some(capture) = capture {
                if let Some(backup) = capture.finish().await {
                    if let Some(previous) = self.backup.try_get_untracked() {
                        if let Some(previous) = previous {
                            let _ = web_sys::Url::revoke_object_url(&previous.url);
                        }
                        self.backup.set(Some(backup));
                    } else {
                        let _ = web_sys::Url::revoke_object_url(&backup.url);
                    }
                }
                if let Some(socket) = original_socket {
                    socket.send(serde_json::json!({ "type": "stop" }));
                }
            }
            let active = || {
                self.state.try_get_untracked() == Some(RecorderState::Processing)
                    && self.session.try_with_value(|current| current == &session) == Some(true)
            };
            for step in 1..=2 {
                TimeoutFuture::new(420).await;
                if !active() { return; }
                self.step.set(step);
            }
            if demo {
                TimeoutFuture::new(520).await;
                if active() {
                    self.finish_notes(models::demo_notes(), None, None, Some("en".into()));
                }
            } else {
                TimeoutFuture::new(85_000).await;
                if active() {
                    self.state.set(RecorderState::Error("The notes service is taking longer than expected. Your audio backup is available below.".into()));
                }
            }
        });
    }

    fn finish_notes(self, notes: Notes, id: Option<String>, title: Option<String>, language: Option<String>) {
        let demo = self.demo.get_untracked();
        let mut transcript = self.finals.get_untracked();
        if demo && transcript.len() < SCRIPT.len() {
            transcript = models::demo_meeting().transcript;
        }
        transcript.sort_by_key(|row| row.at_ms);
        self.partials.set(HashMap::new());
        let duration = transcript.last().map_or(0, |row| row.end_ms);
        let mut notes = notes;
        let mut highlights = self.highlights.get_untracked();
        for item in &mut highlights {
            if let Some(final_row) = transcript.iter().find(|row| row.at_ms == item.at_ms) {
                item.text = final_row.text.clone();
            }
        }
        let names = self.speakers.get_untracked();
        if demo {
            for item in &mut notes.actions {
                if let Some(rename) = [("Maya", 0), ("Noah", 1)].iter().find(|(name, _)| *name == item.owner) {
                    item.owner = models::speaker_name(&names, rename.1);
                }
            }
        }
        let meeting = Meeting {
            id: id.unwrap_or_else(|| self.session.get_value()),
            title: title.unwrap_or_else(|| if demo { "April pilot check-in".into() } else { "Untitled meeting".into() }),
            date: models::date_today(),
            duration_ms: self.elapsed.get_untracked().max(duration),
            language: language.unwrap_or_else(|| self.language.get_untracked()),
            notes,
            transcript,
            speakers: names,
            highlights,
            demo,
        };
        self.show_notes(meeting);
    }

    fn show_notes(self, meeting: Meeting) {
        self.retry_meeting.set(None);
        if let Err(error) = api::save(&meeting) {
            notify(self.toast, &error);
        }
        if !meeting.demo && !meeting.speakers.is_empty() {
            let record = meeting.clone();
            spawn_local(async move {
                let result = api::review(&record, serde_json::json!({ "speakers":record.speakers })).await;
                if let Err(error) = result {
                    if self.toast.try_get_untracked().is_some() { notify(self.toast, &error); }
                }
            });
        }
        self.socket.update_value(|socket| {
            if let Some(socket) = socket.take() {
                socket.close();
            }
        });
        self.meeting.set(Some(meeting));
        self.state.set(RecorderState::Ready);
        scroll_to("notes", true);

    }
}

pub fn notify(toast: RwSignal<String>, message: &str) {
    let message = message.to_owned();
    toast.set(message.clone());
    set_timeout(move || {
        if toast.try_get_untracked().as_ref() == Some(&message) {
            toast.set(String::new());
        }
    }, Duration::from_millis(3600));
}

pub fn reduced_motion() -> bool {
    window().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|media| media.matches())
}

pub fn scroll_to(id: &str, animate: bool) {
    if let Some(target) = document().get_element_by_id(id) {
        let options = ScrollIntoViewOptions::new();
        options.set_behavior(if animate && !reduced_motion() { ScrollBehavior::Smooth } else { ScrollBehavior::Auto });
        target.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

fn install_reveals() {
    let observer = store_value(None::<(IntersectionObserver, Closure<dyn FnMut(js_sys::Array, IntersectionObserver)>)>);
    let frame = move || {
        if observer.try_with_value(|_| ()).is_none() { return; }
        let callback = Closure::<dyn FnMut(js_sys::Array, IntersectionObserver)>::new(
            move |entries: js_sys::Array, observer: IntersectionObserver| {
                for entry in entries.iter().filter_map(|entry| entry.dyn_into::<IntersectionObserverEntry>().ok()) {
                    if entry.is_intersecting() {
                        let target = entry.target();
                        let _ = target.set_attribute("data-revealed", "");
                        observer.unobserve(&target);
                    }
                }
            }
        );
        let settings = IntersectionObserverInit::new();
        settings.set_threshold(&JsValue::from_f64(0.15));
        let Ok(handle) = IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &settings) else { return; };
        if let Ok(nodes) = document().query_selector_all(".rv") {
            for index in 0..nodes.length() {
                if let Some(target) = nodes.item(index).and_then(|node| node.dyn_into::<web_sys::Element>().ok()) {
                    handle.observe(&target);
                }
            }
            if let Some(root) = document().document_element() {
                let _ = root.set_attribute("data-reveals", "");
            }
        }
        observer.set_value(Some((handle, callback)));
    };
    request_animation_frame(frame);
    on_cleanup(move || {
        observer.with_value(|active| {
            if let Some((observer, _)) = active {
                observer.disconnect();
            }
        });
        if let Some(root) = document().document_element() {
            let _ = root.remove_attribute("data-reveals");
        }
    });
}

#[component]
pub fn App() -> impl IntoView {
    auth::provide_session();
    view! {
        <Router>
            <Routes>
                <Route path="/" view=Home/>
                <Route path="/account" view=crate::auth::AccountPage/>
                <Route path="/dashboard" view=DashboardRoute/>
                <Route path="/demo" view=DemoRoute/>
                <Route path="/memory" view=|| view! { <Redirect path="/dashboard#memory"/> }/>
                <Route path="/m/:id" view=OwnerRoute/>
                <Route path="/s/:token" view=SharedRoute/>
                <Route path="/*any" view=|| view! {
                    <main class="missing-route"><h1>"Page unavailable"</h1><a href="/">"Back to RECAP"</a></main>
                }/>
            </Routes>
        </Router>
    }
}

#[component]
fn Home() -> impl IntoView {
    let query = use_query_map();
    view! {
        {move || if query.with(|query| query.get("mock").is_some_and(|value| value == "1")) {
            view! { <Redirect path="/demo#recorder"/> }.into_view()
        } else {
            view! { <Landing/> }.into_view()
        }}
    }
}

#[component]
fn Landing() -> impl IntoView {
    install_reveals();
    view! {
        <RobotCanvas mode=Signal::derive(|| "idle")/>
        <div class="guides" aria-hidden="true"><i></i><i></i><i></i></div>
        <Chrome landing=true/>
        <main id="main-content"><IntroSection/></main>
        <Footer/>
    }
}

#[component]
fn DashboardRoute() -> impl IntoView {
    view! { <RequireAccount><Workspace sample=false/></RequireAccount> }
}

#[component]
fn DemoRoute() -> impl IntoView {
    view! { <Workspace sample=true/> }
}

#[component]
fn Workspace(sample: bool) -> impl IntoView {
    let toast = create_rw_signal(String::new());
    let studio = Studio::new(toast, sample);
    provide_context(studio);

    request_animation_frame(|| {
        if let Ok(hash) = window().location().hash() {
            if let Some(id) = hash.strip_prefix('#') {
                scroll_to(id, false);
            }
        }
    });
    let keypress = window_event_listener(ev::keydown, move |event| {
        let editing = event.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|element| matches!(element.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT") || element.has_attribute("contenteditable"));
        if !editing && !event.repeat() && !event.ctrl_key() && !event.meta_key() && !event.alt_key() && event.key().eq_ignore_ascii_case("h")
            && studio.state.get_untracked().is_recording()
        {
            event.prevent_default();
            studio.highlight(None);
        }
    });
    let ticker = Interval::new(160, move || {
        if studio.state.get_untracked() == RecorderState::Live {
            studio.elapsed.set(studio.current_elapsed());
        }
    });
    on_cleanup(move || {
        keypress.remove();
        drop(ticker);
        studio.replay_timer.update_value(|timer| *timer = None);
        studio.socket.with_value(|socket| { if let Some(socket) = socket { socket.close(); } });
        studio.capture.update_value(|capture| *capture = None);
        if let Some(backup) = studio.backup.get_untracked() {
            let _ = web_sys::Url::revoke_object_url(&backup.url);
        }
    });
    view! {
        <div class="workspace">
            <a class="skip-link" href="#main-content">"Skip to content"</a>
            <header class="workspace-top">
                <a class="brand" href="/" aria-label="RECAP home"><span class="brand-mark" aria-hidden="true"></span>"RECAP"</a>
                <a class="nav-account" href=auth::SIGN_IN>{if sample { "Sign in" } else { "Account" }}</a>
            </header>
            <div class="workspace-layout">
                <nav class="workspace-navigation" aria-label="Workspace">
                    <a href="#recorder">"Recorder"</a>
                    <a href="#history">"Past meetings"</a>
                    <a href="#tasks">"Action items"</a>
                    <a href="#memory">"Conversation memory"</a>
                    <a href="#alerts">"Presence & alerts"</a>
                    <Show when=move || studio.meeting.with(Option::is_some)>
                        <a href="#notes">"Current meeting"</a>
                    </Show>
                </nav>
                <main class="workspace-content" id="main-content">
                    <h1>{if sample { "Sample meeting" } else { "Meeting dashboard" }}</h1>
                    <RecorderSection/>
                    <PresenceControls/>
                    <Show when=move || studio.meeting.with(Option::is_some)>
                        <NotesSection meeting=studio.meeting toast=toast read_only=false/>
                    </Show>
                    <DashboardContent studio=studio sample=sample/>
                </main>
            </div>
            <Toast message=toast/>
        </div>
    }
}

#[component]
fn OwnerRoute() -> impl IntoView {
    let params = use_params_map();
    let key = Signal::derive(move || params.with(|params| params.get("id").cloned().unwrap_or_default()));
    view! {
        {move || if key.with(|id| api::is_demo_id(id)) {
            view! { <LoadedNotes key_signal=key read_only=false/> }.into_view()
        } else {
            view! { <RequireAccount><LoadedNotes key_signal=key read_only=false/></RequireAccount> }.into_view()
        }}
    }
}

#[component]
fn SharedRoute() -> impl IntoView {
    let params = use_params_map();
    let key = Signal::derive(move || params.with(|params| params.get("token").cloned().unwrap_or_default()));
    view! { <LoadedNotes key_signal=key read_only=true/> }
}

#[component]
fn LoadedNotes(key_signal: Signal<String>, read_only: bool) -> impl IntoView {
    let toast = create_rw_signal(String::new());
    let meeting = create_rw_signal(None);
    let loading = create_rw_signal(true);
    let failure = create_rw_signal(String::new());
    create_effect(move |_| {
        let key = key_signal.get();
        loading.set(true);
        failure.set(String::new());
        meeting.set(None);
        spawn_local(async move {
            let result = if read_only { api::shared(&key).await } else { api::meeting(&key).await };
            if key_signal.try_get_untracked().as_ref() != Some(&key) { return; }
            match result {
                Ok(current) => meeting.set(Some(current)),
                Err(error) => failure.set(error),
            }
            loading.set(false);
        });
    });
    request_animation_frame(|| window().scroll_to_with_x_and_y(0.0, 0.0));
    install_reveals();

    view! {
        <RobotCanvas mode=Signal::derive(|| "quote") close_up=true/>
        <div class="guides" aria-hidden="true"><i></i><i></i><i></i></div>
        <Chrome read_only=read_only/>
        <main class="notes-route" id="main-content">
            <Show when=move || loading.get()>
                <section class="route-message" aria-live="polite">
                    <p class="eyebrow">"Opening notes"</p><div class="skeleton"></div><div class="skeleton short"></div>
                </section>
            </Show>
            <Show when=move || !failure.get().is_empty()>
                <section class="route-message" role="alert"><h1>"Notes unavailable"</h1><p>{move || failure.get()}</p><a href="/">"Back to RECAP"</a></section>
            </Show>
            <Show when=move || !loading.get() && failure.get().is_empty()>
                <NotesSection meeting=meeting toast=toast read_only=read_only/>
            </Show>
        </main>
        <Footer/>
        <Toast message=toast/>
    }
}

#[component]
fn Footer() -> impl IntoView {
    view! { <footer class="page-footer"><span class="brand-mark" aria-hidden="true"></span><span>"RECAP · 2026"</span></footer> }
}
