use crate::{app::Studio, models::{self, Utterance, COLORS}};
use gloo_timers::callback::Interval;
use leptos::*;
use std::{collections::HashMap, time::Duration};

const VIRTUAL_ROW: usize = 86;

#[component]
pub fn SpeakerPill(
    speaker: Signal<usize>,
    names: RwSignal<HashMap<usize, String>>,
    #[prop(default = false)] editable: bool,
) -> impl IntoView {
    let editing = create_rw_signal(false);
    let name = move || names.with(|names| models::speaker_name(names, speaker.get()));
    let style = move || format!("--speaker:{}", COLORS[speaker.get() % COLORS.len()]);
    let submit = move |value: String| {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            names.update(|names| { names.insert(speaker.get_untracked(), trimmed.chars().take(40).collect()); });
        }
        editing.set(false);
    };
    let input = create_node_ref::<html::Input>();
    create_effect(move |_| {
        if editing.get() {
            request_animation_frame(move || {
                if let Some(input) = input.get_untracked() {
                    let _ = input.focus();
                    input.select();
                }
            });
        }
    });
    view! {
        {move || if editable && editing.get() {
            view! {
                <input type="text" class="speaker-input" aria-label="Speaker name" maxlength="40" node_ref=input
                    prop:value=name()
                    on:blur=move |event| submit(event_target_value(&event))
                    on:keydown=move |event| {
                        if event.key() == "Enter" {
                            event.prevent_default();
                            submit(event_target_value(&event));
                        } else if event.key() == "Escape" {
                            event.prevent_default();
                            editing.set(false);
                        }
                    }/>
            }.into_view()
        } else if editable {
            view! {
                <button type="button" class="speaker-pill" style=style aria-label=move || format!("Rename {}", name())
                    on:click=move |_| editing.set(true)><i></i>{name}</button>
            }.into_view()
        } else {
            view! { <span class="speaker-pill" style=style><i></i>{name}</span> }.into_view()
        }}
    }
}

#[component]
fn UtteranceRow(
    index: String,
    lookup: Memo<HashMap<String, Utterance>>,
    names: RwSignal<HashMap<usize, String>>,
    studio: Option<Studio>,
    flashing: RwSignal<Option<String>>,
) -> impl IntoView {
    let id = store_value(index);
    let row = create_memo(move |_| lookup.with(|rows| id.with_value(|id| rows.get(id).cloned().unwrap_or_default())));
    let speaker = Signal::derive(move || row.with(|row| row.speaker));
    let partial = move || studio.is_some_and(|studio| studio.partials.with(|rows| rows.contains_key(&id.get_value())));
    let highlighted = move || studio.is_some_and(|studio| {
        let time = row.with(|row| row.at_ms);
        studio.highlights.with(|items| items.iter().any(|item| item.at_ms == time))
    });

    view! {
        <article class="utterance" class:partial=partial class:highlighted=highlighted
            class:flashing=move || flashing.with(|target| target.as_ref() == Some(&id.get_value()))>
            <div class="utterance-info">
                <time class="mono">{move || row.with(|row| models::clock(row.at_ms))}</time>
                <SpeakerPill speaker=speaker names=names editable=studio.is_some()/>
                {studio.map(|studio| view! {
                    <button type="button" class="flag-button mono" title="Highlight this line"
                        on:click=move |_| studio.highlight(Some(row.get_untracked().at_ms))>"⚑" <span>"Highlight"</span></button>
                })}
            </div>
            <p class="utterance-text">{move || row.with(|row| row.text.clone())}</p>
        </article>
    }
}

#[component]
pub fn TranscriptList(
    rows: Signal<Vec<Utterance>>,
    names: RwSignal<HashMap<usize, String>>,
    #[prop(optional)] studio: Option<Studio>,
    #[prop(optional)] target: Option<RwSignal<Option<(u64, u32)>>>,
) -> impl IntoView {
    let panel = create_node_ref::<html::Div>();
    let offset = create_rw_signal(0_usize);
    let follow = create_rw_signal(true);
    let flashing = create_rw_signal(None::<String>);
    let count = create_memo(move |_| rows.with(Vec::len));
    let lookup = create_memo(move |_| rows.with(|rows| {
        rows.iter().map(|row| (row.id.clone(), row.clone())).collect::<HashMap<_, _>>()
    }));
    let visible = create_memo(move |_| {
        let length = count.get();
        if length <= 500 {
            (0, length)
        } else {
            let first = (offset.get() / VIRTUAL_ROW).saturating_sub(7).min(length.saturating_sub(1));
            (first, (first + 28).min(length))
        }
    });
    let jump_live = move || {
        follow.set(true);
        request_animation_frame(move || {
            if let Some(panel) = panel.get_untracked() {
                panel.set_scroll_top(panel.scroll_height());
                offset.set(panel.scroll_top().max(0) as usize);
            }
        });
    };
    if studio.is_some() {
        create_effect(move |_| {
            rows.with(|_| ());
            if follow.get_untracked() {
                jump_live();
            }
        });
    }
    if let Some(target) = target {
        create_effect(move |_| {
            let Some((at_ms, _)) = target.get() else { return };
            let found = rows.with_untracked(|rows| rows.iter().enumerate()
                .min_by_key(|(_, row)| row.at_ms.abs_diff(at_ms))
                .map(|(index, row)| (index, row.id.clone())));
            let Some((index, id)) = found else { return };
            request_animation_frame(move || {
                if let Some(panel) = panel.get_untracked() {
                    let top = if count.get_untracked() > 500 {
                        offset.set(index * VIRTUAL_ROW);
                        (index * VIRTUAL_ROW) as i32
                    } else {
                        let Some(node) = panel.children().item((index + 1) as u32) else { return };
                        (node.get_bounding_client_rect().top() - panel.get_bounding_client_rect().top()) as i32 + panel.scroll_top()
                    };
                    panel.set_scroll_top(top);
                    flashing.set(Some(id.clone()));
                    set_timeout(move || {
                        if flashing.try_get_untracked().flatten().as_ref() == Some(&id) {
                            flashing.set(None);
                        }
                    }, Duration::from_millis(400));
                }
            });
        });
    }

    let announcement = create_rw_signal(String::new());
    if studio.is_some() {
        let timer = Interval::new(850, move || {
            let next = rows.with_untracked(|rows| rows.last().map(|row| {
                let name = names.with_untracked(|names| models::speaker_name(names, row.speaker));
                format!("{name}: {}", row.text)
            }).unwrap_or_default());
            if next != announcement.get_untracked() {
                announcement.set(next);
            }
        });
        on_cleanup(move || drop(timer));
    }

    view! {
        <div class="transcript-frame">
            <div class="transcript-scroll" class:virtual-rows={move || count.get() > 500}
                tabindex="0" aria-label="Transcript" node_ref=panel
                on:scroll=move |_| {
                    if let Some(panel) = panel.get_untracked() {
                        offset.set(panel.scroll_top().max(0) as usize);
                        follow.set(panel.scroll_height() - panel.scroll_top() - panel.client_height() < 42);
                    }
                }>
                <div class="transcript-spacer" aria-hidden="true" style:height=move || format!("{}px", visible.get().0 * VIRTUAL_ROW)></div>
                <For
                    each=move || {
                        let (start, end) = visible.get();
                        rows.with(|rows| rows.iter().skip(start).take(end - start).map(|row| row.id.clone()).collect::<Vec<_>>())
                    }
                    key=|id| id.clone()
                    children=move |id| view! { <UtteranceRow index=id lookup=lookup names=names studio=studio flashing=flashing/> }
                />
                <Show when=move || count.get() == 0>
                    <p class="empty transcript-empty">{if studio.is_some() { "Waiting for the first words…" } else { "No transcript lines match." }}</p>
                </Show>
                <div class="transcript-spacer" aria-hidden="true" style:height=move || format!("{}px", count.get().saturating_sub(visible.get().1) * VIRTUAL_ROW)></div>
            </div>
            <Show when=move || studio.is_some() && !follow.get()>
                <button type="button" class="jump-live mono" on:click=move |_| jump_live()>"JUMP TO LIVE ↓"</button>
            </Show>
            {studio.map(|_| view! { <div class="sr-only" aria-live="polite" aria-atomic="true">{move || announcement.get()}</div> })}
        </div>
    }
}
