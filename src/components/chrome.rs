use crate::auth::{self, Session};
use leptos::*;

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
pub fn Chrome(#[prop(default = false)] landing: bool, #[prop(default = false)] read_only: bool) -> impl IntoView {
    let session = auth::session();
    view! {
        <a class="skip-link" href="#main-content">"Skip to content"</a>
        <header class="site-chrome">
            <nav class="site-nav recap-nav" aria-label="Main navigation">
                <a class="brand" href="/" aria-label="RECAP home">
                    <span class="brand-mark" aria-hidden="true"></span><span>"RECAP"</span>
                </a>
                {if read_only {
                    view! { <div class="nav-right"><span class="status-chip">"Read-only"</span></div> }.into_view()
                } else if landing {
                    view! {
                        <div class="nav-right">
                            <a class="nav-account" href=move || match session.get() {
                                Session::SignedIn { .. } => auth::DASHBOARD,
                                _ => auth::SIGN_IN,
                            }>{move || match session.get() {
                                Session::SignedIn { .. } => "Dashboard",
                                _ => "Sign in",
                            }}</a>
                            <a class="outline-button nav-record" href=auth::START_RECORDING>"Start recording"<Arrow direction="right"/></a>
                        </div>
                    }.into_view()
                } else {
                    view! {
                        <div class="nav-right">
                            <a class="nav-account" href=auth::DASHBOARD>"Dashboard"</a>
                            <a class="outline-button" href=auth::SIGN_IN>
                                {move || if matches!(session.get(), Session::SignedIn { .. }) { "Account" } else { "Sign in" }}
                            </a>
                        </div>
                    }.into_view()
                }}
            </nav>
        </header>
    }
}

#[component]
pub fn Toast(message: RwSignal<String>) -> impl IntoView {
    view! { <div class="toast" class:visible=move || !message.get().is_empty() role="status" aria-live="polite">{move || message.get()}</div> }
}
