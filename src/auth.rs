use leptos::*;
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
    #[wasm_bindgen(js_name = currentUserLabel)]
    fn current_user_label() -> js_sys::Promise;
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

pub async fn account_label() -> String {
    if !configured() { return String::new(); }
    JsFuture::from(current_user_label()).await.ok().and_then(|value| value.as_string()).unwrap_or_default()
}

pub async fn token(expected: &str) -> Result<Option<String>, String> {
    if !configured() { return Ok(None); }
    JsFuture::from(id_token(expected)).await.ok().and_then(|value| value.as_string()).map(Some)
        .ok_or_else(|| "Sign in to access your meetings.".into())
}

pub fn load() {
    if let [Some(key), Some(domain), Some(project)] = SETTINGS {
        if configured() {
            spawn_local(async move { let _ = JsFuture::from(initialize(key, domain, project)).await; });
        }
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
    let account = create_rw_signal(String::new());
    let busy = create_rw_signal(false);
    if configured() {
        spawn_local(async move {
            let _ = account.try_set(account_label().await);
        });
    }
    let submit = move |mode: &'static str| {
        if !configured() { message.set("Accounts haven’t been configured for this deployment.".into()); return; }
        if busy.get_untracked() { return; }
        let email = email.get_untracked();
        if mode == "reset" && email.trim().is_empty() {
            message.set("Enter your email to get a password reset link.".into());
            return;
        }
        busy.set(true);
        message.set(String::new());
        let request = sign_in(mode, email.trim(), &password.get_untracked());
        spawn_local(async move {
            let result = JsFuture::from(request).await;
            if busy.try_get_untracked().is_none() { return; }
            busy.set(false);
            match result {
                Ok(_) if mode == "reset" => message.set("If there’s an account for that email, you’ll receive a reset link.".into()),
                Ok(_) => { let _ = window().location().replace("/#recorder"); }
                Err(error) => message.set(auth_error(error).into()),
            }
        });
    };
    view! {
        <main class="copilot-page account-page" id="main-content">
            <a class="brand" href="/"><span class="brand-mark" aria-hidden="true"></span>"RECAP"</a>
            <section class="paper account-card">
                <h1>"Your account"</h1>
                <Show when=move || !configured()>
                    <p>"Accounts haven’t been configured for this deployment."</p>
                </Show>
                    <Show when=move || account.with(String::is_empty) fallback=move || view! {
                        <p>{move || account.get()}</p>
                        <a class="text-button" href="/memory">"Open conversation memory"</a>
                        <button type="button" class="secondary-button" on:click=move |_| spawn_local(async move {
                            match JsFuture::from(sign_out()).await {
                                Ok(_) => { let _ = window().location().replace("/"); }
                                Err(error) => { let _ = message.try_set(auth_error(error).into()); }
                            }
                        })>"Sign out"</button>
                    }>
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
                    </Show>
                    <p class="account-status" role="status">{move || message.get()}</p>
            </section>
        </main>
    }
}
