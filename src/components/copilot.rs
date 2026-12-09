use crate::{api, models::Meeting};
use leptos::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

#[wasm_bindgen(module = "/copilot.js")]
extern "C" {
    #[wasm_bindgen(js_name = mountPresence)]
    fn mount_presence(root: &web_sys::Element);
    #[wasm_bindgen(js_name = presenceLine)]
    pub fn presence_line(session: &str, id: &str, text: &str, at: f64);
    #[wasm_bindgen(js_name = stopPresence)]
    pub fn stop_presence();
    #[wasm_bindgen(js_name = closePresence)]
    fn close_presence();
    #[wasm_bindgen(js_name = assembleDub)]
    fn assemble_dub(clips: &js_sys::Array) -> js_sys::Promise;
}

fn sounds() -> impl IntoView {
    view! {
        <option value="soft">"Soft tone"</option>
        <option value="chime">"Chime"</option>
        <option value="pulse">"Pulse"</option>
        <option value="custom">"Uploaded sound"</option>
    }
}

#[component]
pub fn PresenceControls() -> impl IntoView {
    let root = create_node_ref::<html::Div>();
    create_effect(move |_| {
        if let Some(node) = root.get() {
            if let Ok(Some(panel)) = node.query_selector("[data-presence]") {
                mount_presence(&panel);
            }
        }
    });
    on_cleanup(|| close_presence());
    view! {
        <div node_ref=root id="alerts">
            <details class="copilot-panel paper" data-presence="">
                <summary>"Meeting presence and alerts"</summary>
                <form class="copilot-form" on:submit=|event| event.prevent_default()>
                    <div class="copilot-fields">
                        <label>"Name to listen for"<input name="name" type="text" maxlength="80" placeholder="Your name"/></label>
                        <label>"Presence"<select name="mode">
                            <option value="listening">"Listening"</option>
                            <option value="away">"Away"</option>
                            <option value="inactive">"Possibly inactive"</option>
                        </select></label>
                        <label>"Direct question sound"<select name="direct">{sounds()}</select></label>
                        <label>"Urgent request sound"<select name="urgent">{sounds()}</select></label>
                        <label>"Upload a sound"<input name="sound" type="file" accept="audio/*"/></label>
                        <label>"Volume"<input name="volume" type="range" min="0" max="1" step="0.05"/></label>
                    </div>
                    <label class="inline-check"><input name="repeat" type="checkbox"/>"Repeat urgent alerts"</label>
                    <div class="copilot-buttons">
                        <button type="button" class="secondary-button" data-enable="">"Enable sounds"</button>
                        <button type="button" class="secondary-button" data-desktop="">"Enable desktop alerts"</button>
                        <button type="button" class="text-button" data-preview="direct">"Preview direct sound"</button>
                        <button type="button" class="text-button" data-preview="urgent">"Preview urgent sound"</button>
                        <button type="button" class="text-button" data-silence="">"Stop repeating"</button>
                    </div>
                    <p class="copilot-help">"Mentions are silent. Direct questions and urgent requests can play a sound while RECAP is open and your device is awake."</p>
                </form>
                <p role="status" class="copilot-status"></p>
                <ol class="copilot-alerts" aria-label="Meeting alerts"></ol>
            </details>
        </div>
    }
}

#[component]
pub fn TaskExport(meeting: RwSignal<Option<Meeting>>) -> impl IntoView {
    let platform = create_rw_signal("jira".to_owned());
    let site = create_rw_signal(String::new());
    let project = create_rw_signal(String::new());
    let email = create_rw_signal(String::new());
    let token = create_rw_signal(String::new());
    let assignee = create_rw_signal(String::new());
    let selected = create_rw_signal(None::<usize>);
    let busy = create_rw_signal(false);
    let feedback = create_rw_signal(String::new());
    let sent = create_rw_signal(Vec::<usize>::new());
    let tasks = move || meeting.with(|record| {
        record.as_ref().map(|record| record.notes.actions.iter().enumerate()
            .filter(|(_, item)| item.confirmed && !item.owner.is_empty())
            .map(|(index, item)| (index, item.task.clone())).collect::<Vec<_>>()).unwrap_or_default()
    });
    view! {
        <details class="copilot-panel paper">
            <summary>"Send a confirmed task"</summary>
            <Show when=move || tasks().is_empty()>
                <p class="copilot-help">"Review and confirm an action item first."</p>
            </Show>
            <form class="copilot-form" on:submit=move |event| {
                event.prevent_default();
                if busy.get_untracked() { return; }
                let Some(record) = meeting.get_untracked() else { return };
                let Some(index) = selected.get_untracked() else { return };
                if sent.with_untracked(|items| items.contains(&index))
                    || !record.notes.actions.get(index).is_some_and(|task| task.confirmed && !task.owner.is_empty())
                { return; }
                busy.set(true);
                feedback.set(String::new());
                let destination = serde_json::json!({
                    "platform": platform.get_untracked(), "site": site.get_untracked(), "project": project.get_untracked(),
                    "account": email.get_untracked(), "token": token.get_untracked(), "assignee": assignee.get_untracked()
                });
                token.set(String::new());
                spawn_local(async move {
                    let result = api::send_task(&record.id, index, destination).await;
                    if busy.try_get_untracked().is_none() { return; }
                    busy.set(false);
                    match result {
                        Ok(id) => {
                            sent.update(|items| items.push(index));
                            selected.set(None);
                            feedback.set(format!("Created task {id}."));
                        }
                        Err(error) => feedback.set(error),
                    }
                });
            }>
                <label>"Task"<select required prop:value=move || selected.get().map(|index| index.to_string()).unwrap_or_default()
                    on:change=move |event| selected.set(event_target_value(&event).parse().ok())>
                    <option value="">"Select a confirmed task"</option>
                    <For each=tasks key=|(index, _)| *index children=move |(index, title)| view! {
                        <option value=index.to_string() disabled=move || sent.with(|items| items.contains(&index))>{title}</option>
                    }/>
                </select></label>
                <div class="copilot-fields">
                    <label>"Task tracker"<select on:change=move |event| {
                        platform.set(event_target_value(&event));
                        site.set(String::new());
                        token.set(String::new());
                        assignee.set(String::new());
                    }><option value="jira">"Jira Cloud"</option><option value="azure">"Azure DevOps"</option></select></label>
                    <label>{move || if platform.get() == "jira" { "Jira site prefix" } else { "Azure DevOps organization" }}
                        <input required maxlength="63" prop:value=move || site.get() autocomplete="off"
                            on:input=move |event| site.set(event_target_value(&event))/></label>
                    <label>{move || if platform.get() == "jira" { "Jira project key" } else { "Azure project" }}
                        <input required maxlength="160" on:input=move |event| project.set(event_target_value(&event))/></label>
                    <Show when=move || platform.get() == "jira">
                        <label>"Jira account email"<input type="email" required autocomplete="off"
                            on:input=move |event| email.set(event_target_value(&event))/></label>
                    </Show>
                    <label>{move || if platform.get() == "jira" { "Jira API token" } else { "Azure personal access token" }}
                        <input type="password" required autocomplete="off" prop:value=move || token.get()
                            on:input=move |event| token.set(event_target_value(&event))/></label>
                    <label>{move || if platform.get() == "jira" { "Assignee account ID (optional)" } else { "Assignee login (optional)" }}
                        <input prop:value=move || assignee.get() autocomplete="off" on:input=move |event| assignee.set(event_target_value(&event))/></label>
                </div>
                <button type="submit" class="secondary-button" disabled=move || busy.get() || selected.with(Option::is_none)>
                    {move || if busy.get() { "Sending…" } else { "Create task in tracker" }}
                </button>
                <p class="copilot-status" role="status">{move || feedback.get()}</p>
            </form>
        </details>
    }
}

#[component]
pub fn Dubbing(meeting: RwSignal<Option<Meeting>>, #[prop(default = false)] expanded: bool) -> impl IntoView {
    let language = create_rw_signal("hi-IN".to_owned());
    let progress = create_rw_signal(String::new());
    let output = create_rw_signal(String::new());
    let busy = create_rw_signal(false);
    on_cleanup(move || {
        if let Some(url) = output.try_get_untracked().filter(|url| !url.is_empty()) {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
    });
    let start = move |_| {
        let Some(record) = meeting.get_untracked() else { return };
        if busy.get_untracked() { return; }
        busy.set(true);
        progress.set("Translating and generating speech…".into());
        let old = output.get_untracked();
        if !old.is_empty() { let _ = web_sys::Url::revoke_object_url(&old); output.set(String::new()); }
        let language = language.get_untracked();
        spawn_local(async move {
            let result = async {
                let clips = js_sys::Array::new();
                let mut index = 0;
                loop {
                    if meeting.try_get_untracked().flatten().as_ref().map(|item| item.id.as_str()) != Some(record.id.as_str()) {
                        return Err("Dubbing was cancelled.".to_owned());
                    }
                    let part = api::dub_part(&record.id, &language, index).await?;
                    clips.push(&part.audio.into());
                    index += 1;
                    let _ = progress.try_set(format!("Generated {index} of {} parts…", part.total));
                    if index >= part.total { break; }
                }
                JsFuture::from(assemble_dub(&clips)).await.ok().and_then(|value| value.as_string())
                    .ok_or_else(|| "The browser couldn’t assemble the audio.".to_owned())
            }.await;
            if busy.try_get_untracked().is_none() {
                if let Ok(url) = result { let _ = web_sys::Url::revoke_object_url(&url); }
                return;
            }
            busy.set(false);
            match result {
                Ok(url) => { output.set(url); progress.set("Dub ready.".into()); }
                Err(error) => progress.set(error),
            }
        });
    };
    view! {
        <details class="copilot-panel paper" id="meeting-dub" open=expanded>
            <summary>"Dub the meeting"</summary>
            <p class="copilot-help">"Translate the full transcript and create a downloadable recording with a synthetic narrator."</p>
            <div class="copilot-fields">
                <label>"Dub language"<select disabled=move || busy.get() on:change=move |event| language.set(event_target_value(&event))>
                    <option value="hi-IN">"Hindi"</option><option value="en-IN">"English"</option>
                    <option value="ta-IN">"Tamil"</option><option value="te-IN">"Telugu"</option>
                    <option value="bn-IN">"Bengali"</option>
                </select></label>
                <button type="button" class="secondary-button" disabled=move || busy.get() on:click=start>"Generate dub"</button>
            </div>
            <p class="copilot-status" role="status">{move || progress.get()}</p>
            <Show when=move || !output.with(String::is_empty)>
                <audio controls src=move || output.get()></audio>
                <a class="text-button" href=move || output.get() download="recap-meeting-dub.wav">"Download dubbed audio"</a>
            </Show>
        </details>
    }
}
