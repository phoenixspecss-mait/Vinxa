use leptos::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::HtmlCanvasElement;

#[wasm_bindgen(module = "/robot.js")]
extern "C" {
    #[wasm_bindgen(js_name = initRobot)]
    fn init_robot(canvas: &HtmlCanvasElement) -> js_sys::Promise;
    #[wasm_bindgen(js_name = setScroll)]
    fn set_scroll(progress: f64);
    #[wasm_bindgen(js_name = setMode)]
    fn set_mode(mode: &str);
    #[wasm_bindgen(js_name = setLevel)]
    pub fn set_level(level: f64);
    #[wasm_bindgen(js_name = setPointer)]
    fn set_pointer(x: f64, y: f64);
    fn dispose();
}

#[component]
pub fn RobotStage(kind: &'static str, placement: &'static str) -> impl IntoView {
    view! {
        <div class=format!("robot-stage {placement}") data-robot-stage=kind aria-hidden="true">
            <div class="target-decoration"><i></i><i></i><b></b><b></b></div>
        </div>
    }
}

pub fn viewport_height() -> f64 {
    window().inner_height().ok().and_then(|height| height.as_f64()).unwrap_or(1.0).max(1.0)
}

pub fn progress() -> f64 {
    (window().scroll_y().unwrap_or_default() / viewport_height()).clamp(0.0, 2.0)
}

#[component]
pub fn RobotCanvas(mode: Signal<&'static str>, #[prop(default = false)] close_up: bool) -> impl IntoView {
    let canvas = create_node_ref::<html::Canvas>();
    canvas.on_load(move |node| {
        spawn_local(async move {
            let ok = JsFuture::from(init_robot(&node)).await.ok().and_then(|value| value.as_bool()).unwrap_or(false);
            if ok {
                set_scroll(if close_up { 2.0 } else { progress() });
                if let Some(mode) = mode.try_get_untracked() {
                    set_mode(mode);
                }
                let _ = document().document_element().map(|root| root.set_attribute("data-robot", "ready"));
            } else {
                node.set_hidden(true);
                if node.is_connected() {
                    let _ = document().document_element().map(|root| root.set_attribute("data-robot", "unavailable"));
                }
            }
        });
    });
    create_effect(move |_| set_mode(mode.get()));
    let scroll = window_event_listener(ev::scroll, move |_| {
        if !close_up {
            set_scroll(progress());
        }
    });
    let pointer = window_event_listener(ev::pointermove, move |event| {
        if event.pointer_type() == "mouse" {
            let width = window().inner_width().ok().and_then(|width| width.as_f64()).unwrap_or(1.0).max(1.0);
            let x = f64::from(event.client_x()) / width * 2.0 - 1.0;
            let y = f64::from(event.client_y()) / viewport_height() * 2.0 - 1.0;
            set_pointer(x, y);
        }
    });
    on_cleanup(move || {
        scroll.remove();
        pointer.remove();
        dispose();
        if let Some(root) = document().document_element() {
            let _ = root.remove_attribute("data-robot");
        }
    });
    view! { <canvas class="robot-canvas" aria-hidden="true" node_ref=canvas></canvas> }
}
