use leptos::*;
use leptos_router::Redirect;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};

const SETTINGS: [Option<&str>; 3] = [
    option_env!("RECAP_FIREBASE_API_KEY"),
    option_env!("RECAP_FIREBASE_AUTH_DOMAIN"),
    option_env!("RECAP_FIREBASE_PROJECT_ID"),
];

#[wasm_bindgen(module = "/auth.js")]
extern "C" {
    #[wasm_bindgen(js_name = initialize)]
    fn initialize(key: &str, domain: &str, project: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_name = currentUserId)]
    fn current_user_id() -> String;
    #[wasm_bindgen(js_name = observeAccount)]
    fn observe_account(on_change: &js_sys::Function) -> js_sys::Promise;
    #[wasm_bindgen(js_name = idToken)]
    fn id_token(expected: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_name = signIn)]
    fn sign_in(mode: &str, email: &str, password: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_name = signOut)]
    fn sign_out() -> js_sys::Promise;
}

pub fn configured() -> bool {
    SETTINGS.iter().all(|setting| setting.is_some_and(|value| !value.trim().is_empty()))
}

fn google_enabled() -> bool {
    configured() && option_env!("RECAP_GOOGLE_SIGN_IN") == Some("1")
}

pub fn uid() -> String {
    current_user_id()
}

pub async fn token(expected: &str) -> Result<Option<String>, String> {
    if !configured() { return Ok(None); }
    JsFuture::from(id_token(expected)).await.ok().and_then(|value| value.as_string()).map(Some)
        .ok_or_else(|| "Sign in to access your meetings.".into())
}

#[derive(Clone, PartialEq, Eq)]
pub enum Session {
    Unavailable,
    Loading,
    SignedOut,
    SignedIn { uid: String, label: String },
}

pub fn session() -> ReadSignal<Session> {
    expect_context()
}

pub fn provide_session() {
    let (status, set_status) = create_signal(Session::Unavailable);
    provide_context(status);
    if let [Some(key), Some(domain), Some(project)] = SETTINGS {
        if configured() {
            set_status.set(Session::Loading);
            let init = initialize(key.trim(), domain.trim(), project.trim());
            // The listener belongs to the app root and survives page navigation.
            let on_change = Closure::<dyn FnMut(String, String)>::new(move |uid: String, label: String| {
                let next = if uid.is_empty() { Session::SignedOut } else { Session::SignedIn { uid, label } };
                let _ = set_status.try_set(next);
            });
            let listener = observe_account(on_change.as_ref().unchecked_ref());
            on_change.forget();
            spawn_local(async move {
                if JsFuture::from(listener).await.is_err() {
                    let _ = set_status.try_set(Session::Unavailable);
                }
                let _ = JsFuture::from(init).await;
            });
        }
    }
}

pub const SIGN_IN: &str = "/account";
pub const START_RECORDING: &str = "/account?next=%2Fdashboard%23recorder";
pub const DASHBOARD: &str = "/dashboard";

fn safe_return(path: &str) -> bool {
    if path.starts_with("//") || path.contains('\\') || path.chars().any(char::is_control) { return false; }
    let route = path.split(['?', '#']).next().unwrap_or_default();
    matches!(route, "/dashboard" | "/memory")
        || route.strip_prefix("/m/").is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
}

#[component]
pub fn RequireAccount(children: ChildrenFn) -> impl IntoView {
    let status = session();
    let content = store_value(children);
    view! {
        {move || match status.get() {
            Session::Loading => view! { <main class="copilot-page"><p role="status">"Checking your session…"</p></main> }.into_view(),
            Session::SignedOut => {
                let location = window().location();
                let path = location.pathname().unwrap_or_default()
                    + &location.search().unwrap_or_default() + &location.hash().unwrap_or_default();
                let next = js_sys::encode_uri_component(&path).as_string().unwrap_or_default();
                view! { <Redirect path=format!("/account?next={next}")/> }.into_view()
            }
            Session::SignedIn { .. } => content.with_value(|render| render()).into_view(),
            Session::Unavailable => view! {
                <main class="copilot-page">
                    <h1>"Sign-in unavailable"</h1>
                    <p>"The workspace needs a working account connection. Try reloading, or explore the sample meeting."</p>
                    <a class="text-button" href="/demo">"Try the demo"</a>
                </main>
            }.into_view(),
        }}
    }
}

fn auth_error(error: JsValue) -> &'static str {
    let code = js_sys::Reflect::get(&error, &"code".into()).ok().and_then(|value| value.as_string());
    match code.as_deref() {
        Some("auth/invalid-credential" | "auth/wrong-password" | "auth/user-not-found") => "Check your email and password.",
        Some("auth/email-already-in-use") => "That email already has an account. Switch to Sign in.",
        Some("auth/weak-password") => "Use a password that meets the account requirements.",
        Some("auth/popup-blocked") => "Allow pop-ups for RECAP and try Google sign-in again.",
        Some("auth/popup-closed-by-user") => "The Google sign-in window was closed.",
        Some("auth/unauthorized-domain" | "auth/operation-not-allowed") => "This sign-in method is unavailable on this deployment.",
        _ => "Sign-in is temporarily unavailable. Try again.",
    }
}

#[component]
pub fn AccountPage() -> impl IntoView {
    let create = create_rw_signal(false);
    let email = create_rw_signal(String::new());
    let password = create_rw_signal(String::new());
    let message = create_rw_signal(String::new());
    let busy = create_rw_signal(false);
    let status = session();
    let params = leptos_router::use_query_map();
    let next = move || params.with(|query| query.get("next").filter(|path| safe_return(path)).cloned());
    let submit = move |mode: &'static str| {
        if busy.get_untracked() { return; }
        let email = email.get_untracked();
        if mode == "reset" && email.trim().is_empty() {
            message.set("Enter your email to get a password reset link.".into());
            return;
        }
        busy.set(true);
        message.set(String::new());
        let request = sign_in(mode, email.trim(), &password.get_untracked());
        let destination = next().unwrap_or_else(|| DASHBOARD.into());
        spawn_local(async move {
            let result = JsFuture::from(request).await;
            if busy.try_get_untracked().is_none() { return; }
            match result {
                Ok(_) if mode == "reset" => {
                    busy.set(false);
                    message.set("If there’s an account for that email, you’ll receive a reset link.".into());
                }
                Ok(_) => { let _ = window().location().replace(&destination); }
                Err(error) => {
                    busy.set(false);
                    message.set(auth_error(error).into());
                }
            }
        });
    };
    view! {
        <main class="copilot-page account-page" id="main-content">
            <a class="brand" href="/"><span class="brand-mark" aria-hidden="true"></span>"RECAP"</a>
            <section class="paper account-card">
                <h1>"Your account"</h1>
                {move || match status.get() {
                    Session::Loading => view! { <p role="status">"Checking your session…"</p> }.into_view(),
                    Session::Unavailable => view! {
                        <p>"Sign-in is unavailable on this deployment."</p><a class="text-button" href="/demo">"Try the demo"</a>
                    }.into_view(),
                    Session::SignedIn { label, .. } => {
                        if busy.get() {
                            return view! { <p role="status">"Opening your dashboard…"</p> }.into_view();
                        }
                        if let Some(destination) = next() {
                            return view! { <Redirect path=destination/> }.into_view();
                        }
                        view! {
                        <p>{label}</p>
                        <a class="dark-button" href=DASHBOARD>"Open dashboard"</a>
                        <button type="button" class="secondary-button" on:click=move |_| spawn_local(async move {
                            match JsFuture::from(sign_out()).await {
                                Ok(_) => { let _ = window().location().replace("/"); }
                                Err(error) => { let _ = message.try_set(auth_error(error).into()); }
                            }
                        })>"Sign out"</button>
                        }.into_view()
                    }
                    Session::SignedOut => view! {
                        <div class="account-modes" role="group" aria-label="Account action">
                            <button type="button" aria-pressed=move || (!create.get()).to_string()
                                on:click=move |_| { create.set(false); message.set(String::new()); }>"Sign in"</button>
                            <button type="button" aria-pressed=move || create.get().to_string()
                                on:click=move |_| { create.set(true); message.set(String::new()); }>"Create account"</button>
                        </div>
                        <Show when=google_enabled>
                            <button type="button" class="secondary-button" disabled=move || busy.get()
                                on:click=move |_| submit("google")>"Continue with Google"</button>
                        </Show>
                        <form class="copilot-form" on:submit=move |event| {
                            event.prevent_default();
                            submit(if create.get_untracked() { "create" } else { "password" });
                        }>
                            <label>"Email"<input type="email" required autocomplete="email" prop:value=move || email.get()
                                on:input=move |event| email.set(event_target_value(&event))/></label>
                            <label>"Password"<input type="password" required prop:value=move || password.get()
                                autocomplete=move || if create.get() { "new-password" } else { "current-password" }
                                on:input=move |event| password.set(event_target_value(&event))/></label>
                            <button type="submit" class="dark-button" disabled=move || busy.get()>
                                {move || if busy.get() { "Please wait…" } else if create.get() { "Create account" } else { "Sign in" }}
                            </button>
                        </form>
                        <Show when=move || !create.get()>
                            <button type="button" class="text-button" disabled=move || busy.get() on:click=move |_| submit("reset")>"Forgot password?"</button>
                        </Show>
                    }.into_view(),
                }}
                    <p class="account-status" role="status">{move || message.get()}</p>
            </section>
        </main>
    }
}
