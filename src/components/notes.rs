use crate::{
    api,
    app::{notify, reduced_motion, scroll_to},
    components::{chrome::Arrow, transcript::TranscriptList},
    models::{self, Meeting, COLORS},
};
use gloo_timers::future::TimeoutFuture;
use leptos::*;
use std::{collections::HashMap, time::Duration};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

type MeetingSignal = RwSignal<Option<Meeting>>;
type Target = RwSignal<Option<(u64, u32)>>;

fn edit(meeting: MeetingSignal, toast: RwSignal<String>, change: impl FnOnce(&mut Meeting)) {
    meeting.update(|meeting| {
        if let Some(meeting) = meeting {
            change(meeting);
            if let Err(error) = api::save(meeting) {
                notify(toast, &error);
            }
        }
    });
}

fn sync_change(meeting: MeetingSignal, toast: RwSignal<String>, change: serde_json::Value) {
    let Some(current) = meeting.get_untracked().filter(|current| !current.demo) else { return };
    spawn_local(async move {
        if let Err(error) = api::review(&current, change).await {
            if toast.try_get_untracked().is_some() { notify(toast, &error); }
        }
    });
}

fn jump_to(target: Target, time: u64) {
    target.update(|current| *current = Some((time, current.map_or(0, |(_, sequence)| sequence.wrapping_add(1)))));
}

#[component]
fn Timestamp(at_ms: u64, target: Target) -> impl IntoView {
    view! {
        <button type="button" class="time-chip mono" title="Show in transcript" on:click=move |_| jump_to(target, at_ms)>
            {models::clock(at_ms)}
        </button>
    }
}

#[component]
fn Decisions(meeting: MeetingSignal, target: Target) -> impl IntoView {
    let decisions = create_memo(move |_| meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.notes.decisions.clone()).unwrap_or_default()));
    let items = move || decisions.get().into_iter().enumerate();
    view! {
        <Show when=move || decisions.with(Vec::is_empty)>
            <p class="empty">"No decisions were captured."</p>
        </Show>
        <ol class="notes-list decisions">
            <For each=items
                key=|(index, item)| (*index, item.at_ms, item.text.clone())
                children=move |(index, item)| view! {
                    <li>
                        <span class="decision-index mono">{format!("{:02}", index + 1)}</span>
                        <div><p>{item.text}</p><Timestamp at_ms=item.at_ms target=target/></div>
                    </li>
                }
            />
        </ol>
    }
}

#[component]
fn ActionItemRow(
    index: usize,
    meeting: MeetingSignal,
    toast: RwSignal<String>,
    target: Target,
    read_only: bool,
    primary: bool,
) -> impl IntoView {
    let action = create_memo(move |_| meeting.with(|meeting| meeting.as_ref().and_then(|meeting| meeting.notes.actions.get(index).cloned())));
    let selected = primary && !read_only && window().location().search().ok()
        .and_then(|query| web_sys::UrlSearchParams::new_with_str(&query).ok())
        .is_some_and(|params| params.get("tool").as_deref() == Some("tasks")
            && params.get("task").and_then(|value| value.parse().ok()) == Some(index));
    let initial = action.get_untracked().filter(|_| selected);
    let reviewing = create_rw_signal(selected);
    let owner = create_rw_signal(initial.as_ref().map(|action| action.owner.clone()).unwrap_or_default());
    let due = create_rw_signal(initial.map(|action| action.due).unwrap_or_default());
    let busy = create_rw_signal(false);
    let feedback = create_rw_signal(String::new());
    view! {
        <li id=primary.then(|| format!("action-{index}")) class:complete=move || action.with(|action| action.as_ref().is_some_and(|action| action.done))>
            <input type="checkbox" disabled=read_only
                aria-label=move || format!("Mark {} complete", action.with(|item| item.as_ref().map(|item| item.task.clone()).unwrap_or_default()))
                prop:checked=move || action.with(|action| action.as_ref().is_some_and(|action| action.done))
                on:change=move |event| {
                    let done = event_target_checked(&event);
                    edit(meeting, toast, |meeting| {
                        if let Some(action) = meeting.notes.actions.get_mut(index) { action.done = done; }
                    });
                    sync_change(meeting, toast, serde_json::json!({ "action": { "index":index, "done":done } }));
                }/>
            {move || action.get().map(|item| view! {
                <div>
                    <p>{item.task}</p>
                    <div class="action-meta">
                        <span class="person-chip">{if item.owner.is_empty() { "Owner needs confirmation".to_owned() } else { item.owner }}</span>
                        <span class="due-chip mono">{if item.due.is_empty() { "No deadline set".to_owned() } else { item.due }}</span>
                        <Timestamp at_ms=item.at_ms target=target/>
                    </div>
                    {(!read_only).then(|| view! {
                        <button type="button" class="text-button" on:click=move |_| {
                            let Some(current) = action.get_untracked() else { return };
                            owner.set(current.owner);
                            due.set(current.due);
                            feedback.set(String::new());
                            reviewing.update(|visible| *visible = !*visible);
                        }>{move || if action.with(|value| value.as_ref().is_some_and(|item| item.confirmed)) { "Confirmed · Edit" } else { "Review task" }}</button>
                    })}
                </div>
            })}
            <Show when=move || reviewing.get() && !read_only>
                <form class="copilot-form task-review" on:submit=move |event| {
                    event.prevent_default();
                    if busy.get_untracked() { return; }
                    let owner = owner.get_untracked().trim().to_owned();
                    let due = due.get_untracked().trim().to_owned();
                    if owner.is_empty() {
                        feedback.set("Who owns this task?".into());
                        return;
                    }
                    let Some(mut updated) = meeting.get_untracked() else { return };
                    let Some(task) = updated.notes.actions.get_mut(index) else { return };
                    task.owner = owner.clone();
                    task.due = due.clone();
                    task.confirmed = true;
                    let id = updated.id.clone();
                    busy.set(true);
                    feedback.set(String::new());
                    spawn_local(async move {
                        let result = api::review(&updated, serde_json::json!({
                            "action": {"index":index, "owner":owner, "due":due, "confirmed":true}
                        })).await;
                        if busy.try_get_untracked().is_none() { return; }
                        busy.set(false);
                        match result {
                            Ok(()) if meeting.with_untracked(|entry| entry.as_ref().is_some_and(|entry| entry.id == id)) => {
                                edit(meeting, toast, |entry| {
                                    if let Some(task) = entry.notes.actions.get_mut(index) {
                                        task.owner = owner;
                                        task.due = due;
                                        task.confirmed = true;
                                    }
                                });
                                reviewing.set(false);
                            }
                            Ok(()) => {}
                            Err(error) => feedback.set(error),
                        }
                    });
                }>
                    <label>"Confirm owner"<input type="text" required maxlength="100" prop:value=move || owner.get()
                        on:input=move |event| owner.set(event_target_value(&event))/></label>
                    <label>"Deadline"<input type="text" maxlength="100" placeholder="YYYY-MM-DD or agreed deadline" prop:value=move || due.get()
                        on:input=move |event| due.set(event_target_value(&event))/></label>
                    <button type="submit" class="secondary-button" disabled=move || busy.get()>"Confirm task"</button>
                    <p role="status">{move || feedback.get()}</p>
                </form>
            </Show>
        </li>
    }
}

#[component]
fn ActionItems(meeting: MeetingSignal, toast: RwSignal<String>, target: Target, read_only: bool, #[prop(default = false)] primary: bool) -> impl IntoView {
    let count = move || meeting.with(|meeting| meeting.as_ref().map_or(0, |meeting| meeting.notes.actions.len()));
    view! {
        <Show when=move || count() == 0>
            <p class="empty">"No action items were captured."</p>
        </Show>
        <ul class="notes-list actions">
            <For each=move || 0..count() key=|index| *index children=move |index| view! {
                <ActionItemRow index=index meeting=meeting toast=toast target=target read_only=read_only primary=primary/>
            }/>
        </ul>
    }
}

#[component]
fn ShareBar(meeting: MeetingSignal, toast: RwSignal<String>) -> impl IntoView {
    let token = create_rw_signal(None::<String>);
    let copying = create_rw_signal(false);
    let busy = create_rw_signal(false);
    let seen = store_value(String::new());
    let create = move || {
        let Some(snapshot) = meeting.get_untracked() else { return };
        let id = snapshot.id.clone();
        busy.set(true);
        spawn_local(async move {
            let result = api::create_share(&snapshot).await;
            if meeting.try_get_untracked().flatten().as_ref().map(|meeting| &meeting.id) != Some(&id) {
                return;
            }
            match result {
                Ok(value) => {
                    let saved = api::local(&format!("recap.token.{id}"));
                    token.set(saved.or_else(|| value.rsplit('/').next().map(str::to_owned)));
                }
                Err(error) => notify(toast, &error),
            }
            busy.set(false);
        });
    };
    create_effect(move |_| {
        let id = meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.id.clone()).unwrap_or_default());
        if id.is_empty() || id == seen.get_value() { return; }
        seen.set_value(id.clone());
        let saved = api::local(&format!("recap.token.{id}"));
        token.set(saved);
        busy.set(false);
    });

    view! {
        <div class="share-bar">
            <label for="share-link" class="share-label mono"><i class="signal-mark"></i>"SHARE NOTES"</label>
            <input id="share-link" class="share-input mono" type="text" readonly
                prop:value=move || token.get().and_then(|token| api::share_url(&token).ok()).unwrap_or_default()
                placeholder="Create a read-only link"/>
            <Show when=move || token.with(Option::is_some)
                fallback=move || view! {
                    <button type="button" class="secondary-button mono" disabled=move || busy.get() on:click=move |_| create()>
                        {move || if busy.get() { "CREATING…" } else { "CREATE LINK" }}
                    </button>
                }>
                <button type="button" class="secondary-button mono" on:click=move |_| {
                    let Some(url) = token.get_untracked().and_then(|token| api::share_url(&token).ok()) else { return };
                    spawn_local(async move {
                        if api::copy(&url).await.is_ok() {
                            let _ = copying.try_set(true);
                            set_timeout(move || { let _ = copying.try_set(false); }, Duration::from_millis(1500));
                        } else if toast.try_get_untracked().is_some() {
                            notify(toast, "Select the link and copy it from the field.");
                        }
                    });
                }>{move || if copying.get() { "COPIED ✓" } else { "COPY LINK" }}</button>
                <button type="button" class="text-button revoke-button" disabled=move || busy.get() on:click=move |_| {
                    let Some(meeting) = meeting.get_untracked() else { return };
                    let Some(current) = token.get_untracked() else { return };
                    busy.set(true);
                    let id = meeting.id.clone();
                    spawn_local(async move {
                        let result = api::revoke(&meeting, &current).await;
                        if seen.try_with_value(|active| active == &id) != Some(true) { return; }
                        match result {
                            Ok(()) => {
                                token.set(None);
                                notify(toast, if meeting.demo { "Demo link revoked in this browser." } else { "Share link revoked." });
                            }
                            Err(error) => notify(toast, &error),
                        }
                        busy.set(false);
                    });
                }>"Revoke"</button>
            </Show>
        </div>
    }
}

#[component]
fn Webhook(meeting: MeetingSignal, toast: RwSignal<String>) -> impl IntoView {
    let target = create_node_ref::<html::Div>();
    let url = create_rw_signal(String::new());
    let busy = create_rw_signal(false);
    let result = create_rw_signal(String::new());
    let dialog = move || target.get_untracked()
        .and_then(|node| node.query_selector("dialog").ok().flatten())
        .and_then(|node| node.dyn_into::<web_sys::HtmlDialogElement>().ok());

    view! {
        <div node_ref=target>
            <button type="button" class="text-button webhook-button" on:click=move |_| {
                result.set(String::new());
                if let Some(dialog) = dialog() { let _ = dialog.show_modal(); }
            }>"Send via webhook" <Arrow/></button>
            <dialog class="modal" aria-label="Send action items">
                <div class="modal-header">
                    <h2>"Send action items"</h2>
                    <form method="dialog"><button type="submit" class="close-button" aria-label="Close">"×"</button></form>
                </div>
                <form class="webhook-form modal-body" on:submit=move |event| {
                    event.prevent_default();
                    let Some(meeting) = meeting.get_untracked() else { return };
                    let endpoint = url.get_untracked().trim().to_owned();
                    busy.set(true);
                    result.set(String::new());
                    spawn_local(async move {
                        let sent = api::send_webhook(&endpoint, &meeting).await;
                        if busy.try_get_untracked().is_none() { return; }
                        busy.set(false);
                        match sent {
                            Ok(()) => {
                                if let Some(dialog) = dialog() { dialog.close(); }
                                notify(toast, "Action items sent.");
                            }
                            Err(error) => result.set(error),
                        }
                    });
                }>
                    <label for="action-webhook">"Webhook URL"</label>
                    <input id="action-webhook" type="url" required autocapitalize="none" spellcheck="false"
                        placeholder="https://" on:input=move |event| url.set(event_target_value(&event))/>
                    <p>"Send the meeting title and confirmed tasks to a webhook that accepts JSON."</p>
                    <Show when=move || !result.with(String::is_empty)>
                        <p class="error-banner" role="alert">{move || result.get()}</p>
                    </Show>
                    <button type="submit" class="dark-button mono" disabled=move || busy.get()>
                        {move || if busy.get() { "SENDING…" } else { "SEND ACTION ITEMS" }}
                    </button>
                </form>
            </dialog>
        </div>
    }
}

#[component]
fn AskBox(meeting: MeetingSignal, target: Target) -> impl IntoView {
    let query = create_rw_signal(String::new());
    let reply = create_rw_signal(String::new());
    let citations = create_rw_signal(Vec::<u64>::new());
    let busy = create_rw_signal(false);
    let submit = move |question: String| {
        let question = question.trim().to_owned();
        if question.is_empty() || busy.get_untracked() { return; }
        let Some(meeting) = meeting.get_untracked() else { return };
        query.set(question.clone());
        reply.set(String::new());
        citations.set(Vec::new());
        busy.set(true);
        spawn_local(async move {
            let result = api::ask(&meeting, &question).await;
            if busy.try_get_untracked().is_none() { return; }
            match result {
                Ok(result) => {
                    if reduced_motion() {
                        reply.set(result.answer);
                    } else {
                        let mut line = String::new();
                        for part in result.answer.split_inclusive(' ') {
                            line.push_str(part);
                            if reply.try_set(line.clone()).is_some() { return; }
                            TimeoutFuture::new(18).await;
                        }
                    }
                    if citations.try_set(result.citations).is_some() { return; }
                }
                Err(error) => { let _ = reply.try_set(error); }
            }
            let _ = busy.try_set(false);
        });
    };
    view! {
        <div class="ask-box paper">
            <div class="card-heading"><span class="mono">"ASK THIS MEETING"</span><span aria-hidden="true">"✳"</span></div>
            <form class="ask-form" on:submit=move |event| { event.prevent_default(); submit(query.get_untracked()); }>
                <input type="text" aria-label="Ask about this meeting" placeholder="Ask about this meeting…" maxlength="300"
                    enterkeyhint="send" prop:value=move || query.get() on:input=move |event| query.set(event_target_value(&event))/>
                <button type="submit" class="dark-button" aria-label="Send question" disabled=move || busy.get()><Arrow direction="right"/></button>
            </form>
            <div class="ask-prompts">
                <button type="button" class="prompt-chip" disabled=move || busy.get() on:click=move |_| submit("What did we decide on pricing?".into())>"What did we decide on pricing?"</button>
                <button type="button" class="prompt-chip" disabled=move || busy.get() on:click=move |_| submit("Who owns what?".into())>"Who owns what?"</button>
            </div>
            <div class="ask-response" aria-busy=move || busy.get().to_string() aria-live="polite">
                <Show when=move || busy.get() || !reply.with(String::is_empty)>
                    <p>{move || if busy.get() && reply.with(String::is_empty) { "Looking through the meeting…".into() } else { reply.get() }}</p>
                    <div class="action-meta">
                        <For each=move || citations.get() key=|time| *time children=move |time| view! { <Timestamp at_ms=time target=target/> }/>
                    </div>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn MeetingNotes(meeting: MeetingSignal, toast: RwSignal<String>, read_only: bool) -> impl IntoView {
    let names = create_rw_signal(HashMap::new());
    create_effect(move |_| {
        names.set(meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.speakers.clone()).unwrap_or_default()));
    });
    let title = move || meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.title.clone()).unwrap_or_default());
    let filter = create_rw_signal(String::new());
    let speaker_filter = create_rw_signal(None::<usize>);
    let params = window().location().search().ok().and_then(|search| web_sys::UrlSearchParams::new_with_str(&search).ok());
    let tool = params.as_ref().and_then(|params| params.get("tool"));
    let at = params.as_ref().and_then(|params| params.get("at")).and_then(|at| at.parse::<u64>().ok());
    let task = params.as_ref().and_then(|params| params.get("task")).and_then(|index| index.parse::<usize>().ok());
    let target = create_rw_signal(at.map(|at| (at, 0)));
    let transcript_open = create_rw_signal(tool.as_deref() == Some("transcript"));
    let open_dub = !read_only && tool.as_deref() == Some("dub");
    let destination = match tool.as_deref() {
        Some("transcript") => Some("full-transcript".to_owned()),
        Some("tasks") if !read_only => Some(task.map_or_else(|| "action-items".into(), |index| format!("action-{index}"))),
        Some("dub") if open_dub => Some("meeting-dub".to_owned()),
        _ => None,
    };
    if let Some(id) = destination {
        request_animation_frame(move || scroll_to(&id, false));
    }
    let selected = create_rw_signal(0_usize);
    let fading = create_rw_signal(false);
    let speaker_ids = create_memo(move |_| {
        meeting.with(|meeting| meeting.as_ref().map(|meeting| {
            let mut speakers = meeting.transcript.iter().map(|row| row.speaker).chain(meeting.speakers.keys().copied()).collect::<Vec<_>>();
            speakers.sort_unstable();
            speakers.dedup();
            speakers
        }).unwrap_or_default())
    });
    let transcript = Signal::derive(move || {
        let term = filter.get().trim().to_lowercase();
        let speaker = speaker_filter.get();
        meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.transcript.iter()
            .filter(|row| speaker.is_none_or(|index| row.speaker == index) && row.text.to_lowercase().contains(&term))
            .cloned().collect::<Vec<_>>()).unwrap_or_default())
    });
    let navigate = move |direction: usize| {
        if fading.get_untracked() { return; }
        if reduced_motion() {
            selected.update(|current| *current = (*current + direction) % 3);
        } else {
            fading.set(true);
            set_timeout(move || {
                let Some(current) = selected.try_get_untracked() else { return };
                selected.set((current + direction) % 3);
                fading.set(false);
            }, Duration::from_millis(450));
        }
    };
    create_effect(move |_| {
        if target.with(Option::is_some) {
            filter.set(String::new());
            speaker_filter.set(None);
            transcript_open.set(true);
            request_animation_frame(|| scroll_to("full-transcript", true));
        }
    });

    view! {
        <div class="notes-heading">
            <div class="speaker-avatars" aria-label="Meeting participants">
                <For each=move || speaker_ids.get() key=|index| *index children=move |index| view! {
                    <span class="avatar" style=move || format!("--speaker:{}", COLORS[index % COLORS.len()])
                        title=move || names.with(|names| models::speaker_name(names, index))>
                        {move || names.with(|names| models::speaker_name(names, index).chars().next().unwrap_or('?').to_uppercase().to_string())}
                    </span>
                }/>
            </div>
            <div class="meeting-title">
                {if read_only { view! { <h2>{title}</h2> }.into_view() } else {
                    view! {
                        <input type="text" aria-label="Meeting title" class="title-input" maxlength="100"
                            prop:value=title
                            on:change=move |event| {
                                let typed = event_target_value(&event);
                                let trimmed = typed.trim();
                                if trimmed.is_empty() {
                                    use wasm_bindgen::JsCast;
                                    if let Some(input) = event.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        input.set_value(&title());
                                    }
                                } else {
                                    edit(meeting, toast, |meeting| meeting.title = trimmed.to_owned());
                                    sync_change(meeting, toast, serde_json::json!({"title":trimmed}));
                                }
                            }
                            on:keydown=move |event| {
                                if event.key() == "Enter" {
                                    event.prevent_default();
                                    if let Some(input) = event.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                        let _ = input.blur();
                                    }
                                }
                            }/>
                    }.into_view()
                }}
                <div class="meeting-meta mono">
                    {move || meeting.with(|meeting| meeting.as_ref().map(|meeting| view! {
                        <time>{meeting.date.clone()}</time><span>{models::clock(meeting.duration_ms)}</span>
                        <span class="language-chip">{models::language_name(&meeting.language).to_owned()}</span>
                    }))}
                </div>
            </div>
            <Show when=move || read_only>
                <span class="status-chip">"READ-ONLY"</span>
            </Show>
        </div>

        <div class="notes-grid">
            <article class="quote-column paper">
                <div class="quote-header">
                    <div class="eyebrow"><i class="signal-mark"></i>{move || ["SUMMARY", "DECISIONS", "ACTION ITEMS"][selected.get()]}</div>
                    <div class="notes-arrows">
                        <button type="button" aria-label="Previous notes panel" on:click=move |_| navigate(2)><Arrow direction="left"/></button>
                        <button type="button" aria-label="Next notes panel" on:click=move |_| navigate(1)><Arrow direction="right"/></button>
                    </div>
                </div>
                <div class="quote-slide" class:fading=move || fading.get()>
                    {move || match selected.get() {
                        1 => view! { <Decisions meeting=meeting target=target/> }.into_view(),
                        2 => view! { <ActionItems meeting=meeting toast=toast target=target read_only=read_only/> }.into_view(),
                        _ => view! {
                            <p class="summary-text">{move || meeting.with(|meeting| meeting.as_ref().map(|meeting| meeting.notes.summary.clone()).unwrap_or_default())}</p>
                            <button type="button" class="text-button copy-summary" on:click=move |_| {
                                let Some(meeting) = meeting.get_untracked() else { return };
                                spawn_local(async move {
                                    let message = if api::copy(&meeting.notes.summary).await.is_ok() { "Summary copied." } else { "Clipboard access is unavailable." };
                                    if toast.try_get_untracked().is_some() { notify(toast, message); }
                                });
                            }>"Copy summary" <Arrow/></button>
                        }.into_view(),
                    }}
                </div>
            </article>
            <aside class="notes-detail paper" aria-label="Decisions and action items">
                <div class="notes-detail-group">
                    <h3 class="eyebrow">"DECISIONS"</h3><Decisions meeting=meeting target=target/>
                </div>
                <div class="notes-detail-group" id="action-items">
                    <h3 class="eyebrow">"ACTION ITEMS"</h3><ActionItems meeting=meeting toast=toast target=target read_only=read_only primary=true/>
                    {(!read_only).then(|| view! { <Webhook meeting=meeting toast=toast/> })}
                </div>
            </aside>
        </div>

        <div class="notes-extras">
            {(!read_only).then(|| view! { <ShareBar meeting=meeting toast=toast/> })}
            <Show when=move || !read_only && meeting.with(|record| record.as_ref().is_some_and(|record| !record.demo))>
                <crate::components::copilot::TaskExport meeting=meeting/>
                <crate::components::copilot::Dubbing meeting=meeting expanded=open_dub/>
            </Show>
            <div class="full-transcript paper" id="full-transcript">
                <button type="button" class="transcript-toggle mono" aria-expanded=move || transcript_open.get().to_string()
                    on:click=move |_| transcript_open.update(|open| *open = !*open)>
                    <span>"FULL TRANSCRIPT"</span><span aria-hidden="true">{move || if transcript_open.get() { "−" } else { "+" }}</span>
                </button>
                <Show when=move || transcript_open.get()>
                    <div class="transcript-controls">
                        <label class="sr-only" for="transcript-search">"Search transcript"</label>
                        <input id="transcript-search" type="search" placeholder="Search transcript" prop:value=move || filter.get()
                            on:input=move |event| filter.set(event_target_value(&event))/>
                        <label class="sr-only" for="transcript-speaker">"Filter by speaker"</label>
                        <select id="transcript-speaker" prop:value=move || speaker_filter.get().map(|index| index.to_string()).unwrap_or_default()
                            on:change=move |event| speaker_filter.set(event_target_value(&event).parse().ok())>
                            <option value="">"All speakers"</option>
                            <For each=move || speaker_ids.get() key=|index| *index children=move |index| view! {
                                <option value=index.to_string()>{move || names.with(|names| models::speaker_name(names, index))}</option>
                            }/>
                        </select>
                    </div>
                    <TranscriptList rows=transcript names=names target=target/>
                </Show>
            </div>
            {(!read_only).then(|| view! { <AskBox meeting=meeting target=target/> })}
        </div>
    }
}

#[component]
pub fn NotesSection(meeting: MeetingSignal, toast: RwSignal<String>, read_only: bool) -> impl IntoView {
    view! {
        <section id="notes" class="notes page-section" aria-label="Meeting notes">
            <div class="section-inner">
                <header class="section-strip rv">
                    <div class="section-label mono"><span class="bracket-number">"01"</span>" NOTES"</div>
                    <Show when=move || meeting.with(|item| item.as_ref().is_some_and(|item| item.demo))>
                        <span class="demo-chip mono"><i></i>"SAMPLE MEETING"</span>
                    </Show>
                </header>
                <Show when=move || meeting.with(Option::is_some)
                    fallback=|| view! {
                        <div class="notes-empty paper">
                            <p class="eyebrow"><i class="signal-mark"></i>"AFTER THE CALL"</p>
                            <h2>"Your meeting, written down."</h2>
                            <p>"Stop a recording to see the summary, decisions, and next steps here."</p>
                            <a class="text-button" href="/m/demo">"View sample notes" <Arrow/></a>
                        </div>
                    }>
                    <MeetingNotes meeting=meeting toast=toast read_only=read_only/>
                </Show>
            </div>
        </section>
    }
}
