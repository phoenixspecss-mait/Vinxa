use crate::{api, app::scroll_to, models::{self, RecorderState}};
use leptos::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlDialogElement;

fn dialog(id: &str) -> Option<HtmlDialogElement> {
    document().get_element_by_id(id)?.dyn_into().ok()
}

pub fn open_menu(panel: RwSignal<&'static str>, name: &'static str) {
    panel.set(name);
    if let Some(dialog) = dialog("recap-menu") {
        let _ = dialog.show_modal();
    }
}

pub fn navigate(event: ev::MouseEvent, id: &'static str, home: bool) {
    if home && !event.meta_key() && !event.ctrl_key() && !event.shift_key() && !event.alt_key() {
        event.prevent_default();
        scroll_to(id, true);
    }
}

#[component]
pub fn Arrow(#[prop(default = "up")] direction: &'static str) -> impl IntoView {
    let path = match direction {
        "down" => "M8 3v10m-4-4 4 4 4-4",
        "right" => "M3 8h10m-4-4 4 4-4 4",
        "left" => "M13 8H3m4-4L3 8l4 4",
        "chevron" => "m4 6 4 4 4-4",
        _ => "M4 12 12 4M5 4h7v7",
    };
    view! { <svg class="icon" width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d=path stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>
    </svg> }
}

#[component]
pub fn Chrome(
    state: RwSignal<RecorderState>,
    elapsed: RwSignal<u64>,
    scroll_top: RwSignal<f64>,
    home: bool,
    read_only: bool,
) -> impl IntoView {
    let banner = create_rw_signal(true);
    let panel = create_rw_signal("menu");
    let intro_href = if home { "#intro" } else { "/" };
    let recorder_href = if home { "#recorder" } else { "/#recorder" };
    let notes_href = if home { "#notes" } else { "/#notes" };
    let show_banner = move || home && banner.get() && scroll_top.get() <= 40.0;
    let status = move || match state.get() {
        RecorderState::Idle | RecorderState::Error(_) => "IDLE".to_owned(),
        RecorderState::RequestingPermission => "CONNECTING".to_owned(),
        RecorderState::Live => format!("LIVE {}", models::clock(elapsed.get())),
        RecorderState::Paused => format!("PAUSED {}", models::clock(elapsed.get())),
        RecorderState::Processing => "PROCESSING".to_owned(),
        RecorderState::Ready => "READY".to_owned(),
    };
    let past = create_rw_signal(Vec::<crate::models::Meeting>::new());
    let past_message = create_rw_signal(String::new());
    let signed_in = create_rw_signal(false);
    if !read_only && crate::auth::configured() {
        spawn_local(async move {
            let _ = signed_in.try_set(!crate::auth::account_label().await.is_empty());
        });
    }
    let open = move |name| {
        if name == "past" {
            if crate::auth::configured() {
                past.set(Vec::new());
                past_message.set("Loading your saved meetings…".into());
                spawn_local(async move {
                    match api::saved_history().await {
                        Ok(meetings) => {
                            let _ = past.try_set(meetings);
                            let _ = past_message.try_set(String::new());
                        }
                        Err(error) => { let _ = past_message.try_set(error); }
                    }
                });
            } else {
                past.set(api::history());
            }
        }
        open_menu(panel, name);
    };

    view! {
        <a class="skip-link" href="#main-content">"Skip to content"</a>
        <header class="site-chrome" class:banner-on=show_banner>
            <div class="announcement" aria-hidden=move || (!show_banner()).to_string()>
                <a href=recorder_href tabindex=move || if show_banner() { "0" } else { "-1" } on:click=move |event| navigate(event, "recorder", home)>
                    <span class="announcement-flare" aria-hidden="true"></span>
                    <span><strong>"New:"</strong>" RECAP V1 Is Here – Notes Before Your Next Call"</span>
                    <Arrow/>
                </a>
                <button type="button" class="announcement-close" tabindex=move || if show_banner() { "0" } else { "-1" } aria-label="Dismiss announcement" on:click=move |_| banner.set(false)>"×"</button>
            </div>
            <nav class="site-nav" aria-label="Main navigation">
                <a class="brand" href=intro_href aria-label="RECAP home" on:click=move |event| navigate(event, "intro", home)>
                    <span class="brand-mark" aria-hidden="true"></span><span>"RECAP"</span>
                </a>
                {if read_only {
                    view! { <div class="shared-nav"><span class="status-chip">"READ-ONLY"</span></div> }.into_view()
                } else {
                    view! {
                        <div class="nav-links">
                            <button type="button" on:click=move |_| open("how")>"How it works" <Arrow direction="chevron"/></button>
                            <button type="button" on:click=move |_| open("pricing")>"Pricing"</button>
                            <button type="button" on:click=move |_| open("past")>"Meetings"</button>
                            <button type="button" on:click=move |_| open("contact")>"Contact us"</button>
                        </div>
                        <button type="button" class="past-link" on:click=move |_| open("past")>"Past meetings" <Arrow/></button>
                        <div class="nav-right">
                            <a class="nav-account" href="/account">
                                {move || if signed_in.get() { "Account" } else { "Sign in" }}
                            </a>
                            <span class="status-chip" class:is-live=move || state.get() == RecorderState::Live>
                                <i></i>{status}
                            </span>
                            <a class="outline-button nav-record" href=recorder_href on:click=move |event| navigate(event, "recorder", home)>
                                <span class="pair-dots" aria-hidden="true"></span>"START RECORDING"
                            </a>
                        </div>
                    }.into_view()
                }}
            </nav>
        </header>
        {if read_only { ().into_view() } else {
            view! {
                <button id="recap-open-menu" hidden type="button" on:click=move |_| open("menu")></button>
                <dialog class="modal" id="recap-menu">
                    <div class="modal-header">
                        <h2>{move || match panel.get() {
                            "past" => "Past meetings",
                            "how" => "How it works",
                            "pricing" => "Pricing",
                            "contact" => "Contact us",
                            _ => "Menu",
                        }}</h2>
                        <form method="dialog"><button class="close-button" aria-label="Close menu">"×"</button></form>
                    </div>
                    {move || match panel.get() {
                        "past" => view! {
                            <div class="past-list">
                                <p role="status">{move || past_message.get()}</p>
                                <a href="/memory"><span>"Conversation memory"</span><Arrow/></a>
                                <a href="/account"><span>"Account"</span><Arrow/></a>
                                <For each=move || past.get() key=|meeting| meeting.id.clone() children=move |meeting| {
                                    let url = format!("/m/{}", meeting.id);
                                    view! { <a href=url><span>{meeting.title}</span><small>{meeting.date}</small><Arrow/></a> }
                                }/>
                                <a href="/m/demo"><span>"April pilot check-in"</span><small>"SAMPLE"</small><Arrow/></a>
                            </div>
                        }.into_view(),
                        "how" => view! {
                            <div class="modal-body">
                                <ol class="how-list">
                                    <li>"Choose a microphone or a meeting tab and start recording."</li>
                                    <li>"Follow the live transcript and highlight the moments worth keeping."</li>
                                    <li>"Stop to get decisions, action items, and a share link."</li>
                                </ol>
                                <a class="dark-button" href="/?mock=1#recorder">"TRY THE DEMO" <Arrow direction="right"/></a>
                            </div>
                        }.into_view(),
                        "pricing" => view! {
                            <div class="modal-body"><p>"The sample meeting is free to try. Pricing for live transcription hasn’t been announced."</p></div>
                        }.into_view(),
                        "contact" => view! {
                            <div class="modal-body"><p>"RECAP is a fictional product demo. For recording help, see How it works."</p>
                                <button type="button" class="text-button" on:click=move |_| panel.set("how")>"How it works" <Arrow direction="right"/></button>
                            </div>
                        }.into_view(),
                        _ => view! {
                            <div class="menu-list">
                                <a href=intro_href on:click=move |event| { if let Some(dialog) = dialog("recap-menu") { dialog.close(); } navigate(event, "intro", home); }>"Intro" <Arrow/></a>
                                <a href=recorder_href on:click=move |event| { if let Some(dialog) = dialog("recap-menu") { dialog.close(); } navigate(event, "recorder", home); }>"Recorder" <Arrow/></a>
                                <a href=notes_href on:click=move |event| { if let Some(dialog) = dialog("recap-menu") { dialog.close(); } navigate(event, "notes", home); }>"Notes" <Arrow/></a>
                                <button type="button" on:click=move |_| open("past")>"Past meetings" <Arrow/></button>
                            </div>
                        }.into_view(),
                    }}
                </dialog>
            }.into_view()
        }}
    }
}

#[component]
pub fn Rail(section: RwSignal<usize>) -> impl IntoView {
    let dots = (0..14).map(|index| {
        view! { <i class:here=move || index == [0, 4, 8][section.get()]></i> }
    }).collect_view();
    view! {
        <aside class="rail" aria-label="Page sections">
            <div class="rail-steps">
                <div class="rail-dots" aria-hidden="true">{dots}</div>
                <div class="rail-label" style:transform=move || format!("translateY({}px)", [0, 48, 96][section.get()])>
                    {move || ["INTRO", "RECORDER", "NOTES"][section.get()]}
                </div>
                <a href="#intro" aria-label="Intro" class="rail-target rail-intro" on:click=move |e| navigate(e, "intro", true)></a>
                <a href="#recorder" aria-label="Recorder" class="rail-target rail-recorder" on:click=move |e| navigate(e, "recorder", true)></a>
                <a href="#notes" aria-label="Notes" class="rail-target rail-notes" on:click=move |e| navigate(e, "notes", true)></a>
            </div>
            <button type="button" class="rail-menu" on:click=move |_| {
                if let Some(opener) = document().get_element_by_id("recap-open-menu").and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok()) {
                    opener.click();
                }
            }><span aria-hidden="true">"≡"</span>" MENU"</button>
        </aside>
    }
}

#[component]
pub fn Toast(message: RwSignal<String>) -> impl IntoView {
    view! { <div class="toast" class:visible=move || !message.get().is_empty() role="status" aria-live="polite">{move || message.get()}</div> }
}
