use crate::{app::reduced_motion, components::chrome::{navigate, Arrow}, robot::RobotStage};
use gloo_timers::callback::Interval;
use leptos::*;

const PROMPTS: [&str; 4] = [
    "Summarise my standup in three bullet points.",
    "What did we decide on pricing last Tuesday?",
    "List every action item with an owner and a due date.",
    "Share the notes before my next call starts.",
];

#[component]
pub fn IntroSection() -> impl IntoView {
    let text = create_rw_signal(PROMPTS[0].to_owned());
    if !reduced_motion() {
        let mut current = 0;
        let mut start = js_sys::Date::now() - (PROMPTS[0].len() * 38) as f64;
        let mut previous = (0, PROMPTS[0].len());
        let timer = Interval::new(14, move || {
            let typing_ms = PROMPTS[current].len() * 38;
            let passed = (js_sys::Date::now() - start).max(0.0) as usize;
            let length = if passed < typing_ms {
                passed / 38
            } else if passed < typing_ms + 2600 {
                PROMPTS[current].len()
            } else {
                let erased = ((passed - typing_ms - 2600) / 14) * 2;
                if erased > PROMPTS[current].len() {
                    current = (current + 1) % PROMPTS.len();
                    start = js_sys::Date::now() + 170.0;
                    0
                } else {
                    PROMPTS[current].len() - erased
                }
            };
            if previous != (current, length) {
                text.set(PROMPTS[current][..length].to_owned());
                previous = (current, length);
            }
        });
        on_cleanup(move || drop(timer));
    }

    view! {
        <section id="intro" class="hero page-section" aria-labelledby="hero-heading">
            <div class="intro-inner">
                <div class="intro-layout">
                    <div class="intro-content">
                        <div class="prompt-area rv">
                            <div class="prompt-label mono"><span class="tiny-cross" aria-hidden="true">"✳"</span>" ASK RECAP"</div>
                            <div class="prompt-box">
                                <svg width="20" height="20" viewBox="0 0 20 20" fill="none" aria-hidden="true">
                                    <path d="M10 1.8v16.4M1.8 10h16.4M4.2 4.2l11.6 11.6m0-11.6L4.2 15.8" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>
                                </svg>
                                <span class="prompt-text" aria-hidden="true">{move || text.get()}<i class="caret"></i></span>
                                <span class="sr-only">{PROMPTS[0]}</span>
                                <Arrow direction="right"/>
                            </div>
                        </div>
                        <div class="intro-rule rv" aria-hidden="true"><i></i></div>
                        <ul class="features mono rv">
                            <li>"LIVE TRANSCRIPT"</li><li>"SPEAKER LABELS"</li><li>"DECISIONS & ACTIONS"</li><li>"SHAREABLE LINK"</li>
                        </ul>
                        <div class="hero-copy rv">
                            <p class="eyebrow"><i class="signal-mark"></i>"STOP TALKING ABOUT THE MEETING AFTER THE MEETING"</p>
                            <h1 id="hero-heading"><span class="headline-box clipped">"Notes"</span><br/><span class="headline-box">"Instantly"</span></h1>
                            <p class="hero-tagline">"Open a link. Hit record. Share the notes."</p>
                        </div>
                    </div>
                    <RobotStage kind="intro" placement="hero-stage"/>
                </div>
                <div class="intro-bottom rv">
                    <a class="scroll-link mono" href="#recorder" on:click=move |event| navigate(event, "recorder", true)>
                        <span class="scroll-icon"><Arrow direction="down"/></span>"SCROLL"
                    </a>
                    <span class="hero-index mono" aria-hidden="true">"01 / INTRO"</span>
                </div>
            </div>
        </section>
    }
}
