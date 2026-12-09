mod api;
mod app;
mod audio;
mod auth;
mod components;
mod memory;
mod models;
mod robot;
mod ws;

use leptos::*;

fn main() {
    console_error_panic_hook::set_once();
    auth::load();
    mount_to_body(|| view! { <app::App/> });
}
