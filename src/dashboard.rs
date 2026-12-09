use crate::{api, app::Studio, components::chrome::Arrow, memory::MemoryGraph, models::{self, Meeting}};
use leptos::*;

#[component]
pub fn DashboardContent(studio: Studio, sample: bool) -> impl IntoView {
    let search = create_rw_signal(String::new());
    let revision = create_rw_signal(0_u32);
    let history = create_local_resource(
        move || (revision.get(), studio.meeting.with(|record| record.as_ref().map(|record| record.id.clone()))),
        move |_| async move {
            if sample {
                let mut records = api::history();
                records.retain(|record| api::is_demo_id(&record.id) && record.id != "demo");
                records.push(models::demo_meeting());
                Ok(records)
            } else {
                api::saved_history().await
            }
        },
    );
    let meetings = Signal::derive(move || {
        let mut saved = history.get().and_then(Result::ok).unwrap_or_default();
        if let Some(record) = studio.meeting.get() {
            saved.retain(|item| item.id != record.id);
            saved.insert(0, record);
        }
        saved
    });
    let filtered = move || {
        let query = search.get().trim().to_lowercase();
        meetings.get().into_iter().filter(|record| {
            query.is_empty() || record.title.to_lowercase().contains(&query)
                || record.notes.summary.to_lowercase().contains(&query)
        }).collect::<Vec<_>>()
    };
    let tasks = move || meetings.get().into_iter().flat_map(|record| {
        let id = record.id;
        let title = record.title;
        record.notes.actions.into_iter().enumerate().map(move |(index, task)| (id.clone(), title.clone(), index, task))
    }).collect::<Vec<_>>();

    view! {
        <section class="workspace-card" id="history" aria-labelledby="history-title">
            <header class="workspace-section-heading">
                <h2 id="history-title">"Past meetings"</h2>
                <button class="text-button" type="button" on:click=move |_| revision.update(|value| *value = value.wrapping_add(1))>
                    "Refresh"
                </button>
            </header>
            <label class="workspace-search">
                <span class="sr-only">"Search past meetings"</span>
                <input type="search" placeholder="Search meeting titles and summaries" enterkeyhint="search"
                    on:input=move |event| search.set(event_target_value(&event))/>
            </label>
            <Show when=move || history.loading().get()>
                <p class="empty" role="status">"Loading meetings…"</p>
            </Show>
            {move || history.get().and_then(Result::err).map(|error| view! {
                <p class="error-banner" role="alert">{error}</p>
            })}
            <Show when=move || history.get().is_some_and(|result| result.is_ok()) && filtered().is_empty()>
                <p class="empty">{move || if search.with(|value| value.trim().is_empty()) {
                    "Your recordings will appear here after the meeting."
                } else { "No meetings match that search." }}</p>
            </Show>
            <ul class="workspace-records">
                <For each=filtered key=|record| (record.id.clone(), record.title.clone(), record.notes.summary.clone(), record.duration_ms)
                    children=move |record| {
                    let notes = format!("/m/{}", record.id);
                    let transcript = format!("{notes}?tool=transcript");
                    let dub = format!("{notes}?tool=dub");
                    let can_dub = !api::is_demo_id(&record.id) && !record.notes.summary.is_empty();
                    view! {
                        <li>
                            <div>
                                <a href=notes class="workspace-record-title">{record.title}</a>
                                <small>{record.date}" · "{models::clock(record.duration_ms)}</small>
                                {(!record.notes.summary.is_empty()).then(|| view! { <p>{record.notes.summary}</p> })}
                            </div>
                            <div class="workspace-record-links">
                                <a class="text-button" href=transcript>"Transcript"<Arrow/></a>
                                {can_dub.then(|| view! { <a class="text-button" href=dub>"Dub audio"<Arrow/></a> })}
                            </div>
                        </li>
                    }
                }/>
            </ul>
        </section>
        <section class="workspace-card" id="tasks" aria-labelledby="tasks-title">
            <header class="workspace-section-heading"><h2 id="tasks-title">"Action items"</h2></header>
            <p class="workspace-description">"Open an action to confirm its owner and deadline or send it to your task tracker."</p>
            <Show when=move || history.get().is_some_and(|result| result.is_ok()) && tasks().is_empty()>
                <p class="empty">"No action items yet."</p>
            </Show>
            <ul class="workspace-records">
                <For each=tasks key=|(id, title, index, task)| (id.clone(), title.clone(), *index, task.task.clone(),
                    task.owner.clone(), task.due.clone(), task.confirmed, task.done)
                    children=move |(id, title, index, task)| {
                        let href = format!("/m/{id}?tool=tasks&task={index}");
                        let owner = if task.owner.is_empty() { "Owner needed".into() } else { task.owner };
                        let due = if task.due.is_empty() { "No deadline".into() } else { task.due };
                        let status = if task.done { "Complete" } else if task.confirmed { "Confirmed" } else { "Needs review" };
                        view! {
                            <li>
                                <div>
                                    <a href=href class="workspace-record-title">{task.task}</a>
                                    <small>{title}" · "{owner}" · "{due}</small>
                                </div>
                                <span class="status-chip">{status}</span>
                            </li>
                        }
                    }/>
            </ul>
        </section>
        <section class="workspace-card" id="memory" aria-labelledby="memory-title">
            <header class="workspace-section-heading"><h2 id="memory-title">"Conversation memory"</h2></header>
            <Show when=move || !meetings.with(Vec::is_empty) fallback=|| view! {
                <p class="empty">"Save a meeting to explore the people, topics, and decisions it connects."</p>
            }>
                <MemoryGraph meetings=meetings/>
            </Show>
        </section>
    }
}
