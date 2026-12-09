use crate::{app::Studio, components::{chrome::Arrow, transcript::TranscriptList}, models::{self, RecorderState, Source}, robot};
use gloo_timers::callback::Interval;
use leptos::*;

#[component]
fn SourcePicker(studio: Studio) -> impl IntoView {
    view! {
        <div class="source-picker">
            <div class="source-tiles" role="group" aria-label="Recording source">
                <button type="button" class="source-tile" class:selected=move || studio.source.get() == Source::Mic
                    aria-pressed=move || (studio.source.get() == Source::Mic).to_string()
                    on:click=move |_| studio.source.set(Source::Mic)>
                    <span class="tile-index mono">"01"</span>
                    <svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <rect x="9" y="2.5" width="6" height="12" rx="3" stroke="currentColor" stroke-width="1.25"/>
                        <path d="M5.5 10.5v1a6.5 6.5 0 0 0 13 0v-1M12 18v3.5m-3 0h6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>
                    </svg>
                    <span>"Microphone"</span>
                </button>
                <button type="button" class="source-tile" class:selected=move || studio.source.get() == Source::Tab
                    aria-pressed=move || (studio.source.get() == Source::Tab).to_string()
                    on:click=move |_| studio.source.set(Source::Tab)>
                    <span class="tile-index mono">"02"</span>
                    <svg width="24" height="24" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <rect x="3" y="5" width="18" height="14" rx="2" stroke="currentColor" stroke-width="1.25"/>
                        <path d="M3 9h18m-13 5h2l3-2v5l-3-2H8z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/>
                    </svg>
                    <span>"Meeting tab"</span>
                </button>
            </div>
            <Show when=move || studio.source.get() == Source::Tab>
                <p class="source-hint">"Share a tab and tick "<strong>"Also share tab audio"</strong>"."</p>
            </Show>
            <div class="source-preferences">
                <label class="language-select"><span class="mono">"LANGUAGE"</span>
                    <select aria-label="Transcription language" prop:value=move || studio.language.get()
                        on:change=move |event| studio.language.set(event_target_value(&event))>
                        <option value="auto">"Auto"</option><option value="en">"English"</option><option value="hi">"Hindi"</option>
                        <option value="es">"Spanish"</option><option value="fr">"French"</option><option value="de">"German"</option>
                    </select>
                </label>
                <Show when=move || studio.source.get() == Source::Tab>
                    <label class="mix-toggle">
                        <input type="checkbox" prop:checked=move || studio.mix.get()
                            on:change=move |event| studio.mix.set(event_target_checked(&event))/>
                        <span>"Mix my mic into tab audio"</span>
                    </label>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn RecordButton(studio: Studio) -> impl IntoView {
    let requesting = move || studio.state.get() == RecorderState::RequestingPermission;
    view! {
        <button type="button" class="dark-button start-button mono" disabled=requesting
            on:click=move |_| studio.start(studio.demo.get_untracked())>
            <span class="record-dot" aria-hidden="true"></span>
            {move || if requesting() { "WAITING FOR PERMISSION" } else { "START RECORDING" }}
            <Arrow direction="right"/>
        </button>
    }
}

#[component]
fn Waveform(studio: Studio) -> impl IntoView {
    let levels = create_rw_signal(vec![0.04_f64; 60]);
    let mut samples = [128_u8; 256];
    let tick = Interval::new(33, move || {
        let live = studio.state.get_untracked() == RecorderState::Live;
        let mut measure = 0.0;
        if live {
            if let Some(analyser) = studio.analyser.get_untracked() {
                analyser.get_byte_time_domain_data(&mut samples);
                let energy = samples.iter().map(|sample| ((f64::from(*sample) - 128.0) / 128.0).powi(2)).sum::<f64>();
                measure = (4.1 * (energy / samples.len() as f64).sqrt()).min(1.0);
            } else if studio.demo.get_untracked() {
                let t = js_sys::Date::now() / 1000.0;
                measure = ((t * 8.5).sin() * (t * 1.2).cos()).abs() * 0.72 + 0.08;
            }
        }
        robot::set_level(measure);
        levels.update(|values| {
            values.rotate_left(1);
            values[59] = measure.max(0.04);
        });
    });
    on_cleanup(move || drop(tick));
    let bars = (0..60).map(|index| view! {
        <i style:transform=move || format!("scaleY({:.3})", levels.with(|values| values[index]))></i>
    }).collect_view();
    view! { <div class="waveform" aria-hidden="true">{bars}</div> }
}

#[component]
fn LagMeter(studio: Studio) -> impl IntoView {
    view! {
        <span class="lag mono" class:lag-warn=move || (1501..=2000).contains(&studio.lag.get())
            class:lag-high={move || studio.lag.get() > 2000}>
            {move || format!("LAG {} MS", studio.lag.get())}
        </span>
    }
}

#[component]
fn HighlightList(studio: Studio, target: RwSignal<Option<(u64, u32)>>) -> impl IntoView {
    let serial = create_rw_signal(0_u32);
    view! {
        <div class="highlights">
            <div class="card-heading"><span class="mono">"HIGHLIGHTS"</span><kbd title="Highlight the last 20 seconds">"H"</kbd></div>
            <Show when=move || studio.highlights.with(Vec::is_empty)>
                <p class="empty">"Press H to save the last 20 seconds."</p>
            </Show>
            <ul class="highlight-items">
                <For each=move || studio.highlights.get() key=|item| item.at_ms children=move |item| {
                    view! {
                        <li><button type="button" on:click=move |_| {
                            serial.update(|value| *value = value.wrapping_add(1));
                            target.set(Some((item.at_ms, serial.get_untracked())));
                        }><time>{models::clock(item.at_ms)}</time><span>{item.text}</span></button></li>
                    }
                }/>
            </ul>
        </div>
    }
}

#[component]
fn ProcessingCard(studio: Studio) -> impl IntoView {
    view! {
        <div class="processing-card paper" role="status" aria-live="polite">
            <p class="eyebrow">"PREPARING YOUR NOTES"</p>
            <ol>
                {["Finalising transcript", "Summarising", "Extracting decisions & actions"].into_iter().enumerate().map(|(index, text)| view! {
                    <li class:done={move || studio.step.get() > index} class:current=move || studio.step.get() == index>
                        <span class="step-icon">
                            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" aria-hidden="true">
                                <path pathLength="1" d="m2 7 3 3 7-7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
                            </svg>
                        </span>{text}
                    </li>
                }).collect_view()}
            </ol>
            <div class="skeleton"></div><div class="skeleton short"></div>
        </div>
    }
}

#[component]
pub fn RecorderSection() -> impl IntoView {
    let studio = expect_context::<Studio>();
    let rows = Signal::derive(move || {
        let mut rows = studio.finals.get();
        rows.extend(studio.partials.get().into_values());
        rows.sort_by_key(|row| row.at_ms);
        rows
    });
    let target = create_rw_signal(None);
    let active = move || studio.state.get().is_recording();
    let processing = move || studio.state.get() == RecorderState::Processing;
    let live = move || studio.state.get() == RecorderState::Live;
    view! {
        <section id="recorder" class="page-section recorder" aria-labelledby="recorder-heading">
            <div class="section-inner">
                <header class="section-strip rv">
                    <div class="section-label mono"><span class="bracket-number">"02"</span>" RECORDER"</div>
                    <Show when=move || studio.demo.get()>
                        <span class="demo-chip mono"><i></i>"DEMO MODE"</span>
                    </Show>
                </header>
                <h2 class="sr-only" id="recorder-heading">"Meeting recorder"</h2>
                <Show when=move || !active() && !processing()>
                    <div class="recorder-idle rv" data-revealed="">
                        <SourcePicker studio=studio/>
                        <div class="recorder-start">
                            <h3><span class="headline-box clipped">"Your Gateway"</span><br/>"To Instant Notes"</h3>
                            {move || match studio.state.get() {
                                RecorderState::Error(error) => view! { <p class="error-banner" role="alert">{error}</p> }.into_view(),
                                _ => ().into_view(),
                            }}
                            <div class="record-actions">
                                <Show when=move || studio.retry_meeting.with(Option::is_some)>
                                    <button type="button" class="secondary-button mono"
                                        disabled=move || studio.retrying_notes.get() on:click=move |_| studio.retry_notes()>
                                        {move || if studio.retrying_notes.get() { "RETRYING…" } else { "RETRY NOTES" }}
                                    </button>
                                </Show>
                                <RecordButton studio=studio/>
                                <Show when=move || studio.state.get() == RecorderState::RequestingPermission>
                                    <button type="button" class="text-button" on:click=move |_| studio.cancel_permission()>
                                        "Cancel recording setup"
                                    </button>
                                </Show>
                                <Show when=move || !studio.demo.get() && studio.state.get() != RecorderState::RequestingPermission>
                                    <button type="button" class="text-button" on:click=move |_| studio.start(true)>
                                        "Try a sample meeting" <Arrow/>
                                    </button>
                                </Show>
                                <a class="text-button" href="/account">"Account" <Arrow/></a>
                            </div>
                            {move || studio.backup.get().map(|backup| view! {
                                <a class="text-button backup-link" href=backup.url download=backup.filename>"Download audio backup" <Arrow direction="down"/></a>
                            })}
                        </div>
                    </div>
                </Show>
                <Show when=active>
                    <div class="recording-grid">
                        <div class="live-transcript paper">
                            <div class="card-heading">
                                <span class="mono"><i class="live-indicator" class:live=live></i>"LIVE TRANSCRIPT"</span>
                                <span class="mono muted">{move || if studio.demo.get() { "SAMPLE AUDIO" } else if studio.source.get() == Source::Tab { "MEETING TAB" } else { "MICROPHONE" }}</span>
                            </div>
                            <TranscriptList rows=rows names=studio.speakers studio=studio target=target/>
                        </div>
                        <aside class="record-console paper" aria-label="Recording controls">
                            <div class="card-heading">
                                <span class="mono">{move || if live() { "RECORDING" } else { "PAUSED" }}</span><LagMeter studio=studio/>
                            </div>
                            <Show when=move || !studio.online.get()>
                                <div class="connection-banner" role="status"><b>"Reconnecting…"</b><span>"Buffering locally"</span></div>
                            </Show>
                            <Waveform studio=studio/>
                            <time class="record-time">{move || models::clock(studio.elapsed.get())}</time>
                            <HighlightList studio=studio target=target/>
                            <div class="session-controls">
                                <button type="button" class="secondary-button mono" on:click=move |_| studio.pause()>
                                    {move || if live() { "Ⅱ PAUSE" } else { "▶ RESUME" }}
                                </button>
                                <button type="button" class="dark-button mono" on:click=move |_| studio.stop()>
                                    <span class="stop-square" aria-hidden="true"></span>"STOP & GENERATE NOTES"
                                </button>
                            </div>
                        </aside>
                    </div>
                </Show>
                <Show when=processing>
                    <div class="recorder-processing">
                        <ProcessingCard studio=studio/>
                        <Show when=move || !studio.online.get()>
                            <div class="connection-banner" role="status"><b>"Reconnecting…"</b><span>"Buffering locally"</span></div>
                        </Show>
                    </div>
                </Show>
                <crate::components::copilot::PresenceControls/>
                <div class="section-foot" aria-hidden="true"><span></span></div>
            </div>
        </section>
    }
}
