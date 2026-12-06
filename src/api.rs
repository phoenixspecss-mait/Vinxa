use crate::models::{demo_meeting, Meeting};
use gloo_net::http::{Request, RequestBuilder, Response};
use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

const API: Option<&str> = option_env!("RECAP_API_URL");
const WS: Option<&str> = option_env!("RECAP_WS_URL");

fn segment(value: &str) -> String {
    js_sys::encode_uri_component(value).as_string().unwrap_or_default()
}

fn endpoint(path: &str) -> String {
    format!("{}{path}", API.unwrap_or("").trim_end_matches('/'))
}

pub fn websocket_url() -> Option<String> {
    WS.filter(|value| value.starts_with("wss://") || value.starts_with("ws://localhost:")).map(str::to_owned)
}

pub fn query_mock() -> bool {
    let query = leptos::window().location().search().unwrap_or_default();
    web_sys::UrlSearchParams::new_with_str(&query).ok().and_then(|params| params.get("mock")).as_deref() == Some("1")
}

pub fn local<T: for<'de> Deserialize<'de>>(key: &str) -> Option<T> {
    let storage = leptos::window().local_storage().ok().flatten()?;
    serde_json::from_str(&storage.get_item(key).ok().flatten()?).ok()
}

pub fn store<T: Serialize>(key: &str, data: &T) -> Result<(), String> {
    leptos::window().local_storage().ok().flatten()
        .ok_or("Browser storage is unavailable.")?
        .set_item(key, &serde_json::to_string(data).map_err(|error| error.to_string())?)
        .map_err(|_| "Browser storage is full or unavailable.".into())
}

pub fn history() -> Vec<Meeting> {
    let meetings: Vec<Meeting> = local("recap.meetings.v1").unwrap_or_default();
    if crate::auth::configured() {
        return meetings.into_iter().filter(|meeting| is_demo_id(&meeting.id)).collect();
    }
    meetings
}

pub fn save(meeting: &Meeting) -> Result<(), String> {
    if crate::auth::configured() && !meeting.demo {
        return Ok(());
    }
    let mut meetings: Vec<Meeting> = local("recap.meetings.v1").unwrap_or_default();
    meetings.retain(|entry| entry.id != meeting.id);
    meetings.insert(0, meeting.clone());
    store("recap.meetings.v1", &meetings)
}

fn credentials(request: RequestBuilder) -> RequestBuilder {
    request.credentials(if API.is_some_and(|value| !value.is_empty()) {
        RequestCredentials::Include
    } else {
        RequestCredentials::SameOrigin
    })
}

async fn owned(request: RequestBuilder) -> Result<RequestBuilder, String> {
    let request = credentials(request);
    Ok(match crate::auth::token("").await? {
        Some(token) => request.header("Authorization", &format!("Bearer {token}")),
        None => request,
    })
}

pub async fn saved_history() -> Result<Vec<Meeting>, String> {
    if !crate::auth::configured() {
        return Ok(history());
    }
    check(owned(Request::get(&endpoint("/api/meetings"))).await?.send().await)
        .await?.json().await.map_err(|_| "Your meeting history could not be read.".into())
}

pub async fn verify_private_session(expected: &str) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Session { uid: String }
    let token = crate::auth::token(expected).await?
        .ok_or_else(|| "Sign in before recording.".to_owned())?;
    let result: Session = check(credentials(Request::get(&endpoint("/api/account/session")))
        .header("Authorization", &format!("Bearer {token}")).send().await).await
        .map_err(|_| "The server could not verify your private recording session.".to_owned())?
        .json().await.map_err(|_| "The server did not return a private session.".to_owned())?;
    if result.uid != expected { return Err("Sign in again before recording.".into()); }
    Ok(())
}

pub async fn review(meeting: &Meeting, change: serde_json::Value) -> Result<(), String> {
    if meeting.demo {
        return save(meeting);
    }
    let url = endpoint(&format!("/api/meetings/{}/review", segment(&meeting.id)));
    let request = owned(Request::post(&url)).await?.json(&change).map_err(|error| error.to_string())?;
    check(request.send().await).await?;
    Ok(())
}

pub async fn send_task(id: &str, index: usize, destination: serde_json::Value) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Created { id: String }
    let url = endpoint(&format!("/api/meetings/{}/tasks/{index}/send", segment(id)));
    let request = owned(Request::post(&url)).await?.json(&destination).map_err(|error| error.to_string())?;
    let result: Created = check(request.send().await).await?.json().await
        .map_err(|_| "The task tracker did not return an item ID.".to_owned())?;
    Ok(result.id)
}

#[derive(Deserialize)]
pub struct DubPart {
    pub audio: String,
    pub total: usize,
}

pub async fn dub_part(id: &str, language: &str, index: usize) -> Result<DubPart, String> {
    let url = endpoint(&format!("/api/meetings/{}/dub", segment(id)));
    let request = owned(Request::post(&url)).await?.json(&serde_json::json!({ "language":language, "index":index }))
        .map_err(|error| error.to_string())?;
    check(request.send().await).await?.json().await.map_err(|_| "The dub could not be read.".into())
}

async fn check(result: Result<Response, gloo_net::Error>) -> Result<Response, String> {
    let response = result.map_err(|_| "The notes service could not be reached.".to_owned())?;
    match response.status() {
        200..=299 => Ok(response),
        401 | 403 => Err("You don’t have access to this meeting.".into()),
        404 | 410 => Err("This meeting or share link is unavailable.".into()),
        status => {
            #[derive(Deserialize)]
            struct Failure { message: String }
            Err(response.json::<Failure>().await.map(|result| result.message)
                .unwrap_or_else(|_| format!("The notes service returned HTTP {status}.")))
        }
    }
}

pub async fn meeting(id: &str) -> Result<Meeting, String> {
    if id == "demo" {
        return Ok(demo_meeting());
    }
    if let Some(mut meeting) = history().into_iter().find(|entry| entry.id == id) {
        meeting.demo = is_demo_id(&meeting.id);
        return Ok(meeting);
    }
    check(owned(Request::get(&endpoint(&format!("/api/meetings/{}", segment(id))))).await?.send().await)
        .await?.json().await.map_err(|_| "This meeting could not be read.".into())
}

pub fn is_demo_id(id: &str) -> bool {
    id == "demo" || id.starts_with("demo-")
}

#[derive(Serialize, Deserialize)]
struct LocalShare {
    meeting: Meeting,
    revoked: bool,
}

fn demo_token(token: &str) -> bool {
    token.strip_prefix("demo-").is_some_and(|value| value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub async fn shared(token: &str) -> Result<Meeting, String> {
    if demo_token(token) {
        if let Some(record) = local::<LocalShare>(&format!("recap.share.{token}")) {
            if record.revoked {
                return Err("This demo share link was revoked in this browser.".into());
            }
            let mut meeting = record.meeting;
            meeting.demo = true;
            return Ok(meeting);
        }
        return Ok(demo_meeting());
    }
    check(credentials(Request::get(&endpoint(&format!("/api/shared/{}", segment(token))))).send().await)
        .await?.json().await.map_err(|_| "This shared meeting could not be read.".into())
}

#[derive(Deserialize)]
struct ShareResponse {
    token: String,
}

pub async fn create_share(meeting: &Meeting) -> Result<String, String> {
    let token = if meeting.demo {
        let identifier = crate::models::unique_id();
        let token = format!("demo-{identifier}");
        store(&format!("recap.share.{token}"), &LocalShare { meeting: meeting.clone(), revoked: false })?;
        token
    } else {
        let request = owned(Request::post(&endpoint(&format!("/api/meetings/{}/share", segment(&meeting.id))))).await?
            .json(meeting).map_err(|error| error.to_string())?;
        let response: ShareResponse = check(request.send().await).await?.json().await
            .map_err(|_| "The notes service did not return a share token.".to_owned())?;
        response.token
    };
    let _ = store(&format!("recap.token.{}", meeting.id), &token);
    share_url(&token)
}

pub fn share_url(token: &str) -> Result<String, String> {
    leptos::window().location().origin().map(|origin| format!("{origin}/s/{}", segment(token)))
        .map_err(|_| "Could not build the link.".into())
}

pub async fn revoke(meeting: &Meeting, token: &str) -> Result<(), String> {
    if meeting.demo {
        store(&format!("recap.share.{token}"), &LocalShare { meeting: meeting.clone(), revoked: true })?;
    } else {
        check(owned(Request::delete(&endpoint(&format!("/api/meetings/{}/share", segment(&meeting.id))))).await?.send().await).await?;
    }
    if let Ok(Some(storage)) = leptos::window().local_storage() {
        let _ = storage.remove_item(&format!("recap.token.{}", meeting.id));
    }
    Ok(())
}

#[derive(Deserialize, Clone)]
pub struct Answer {
    pub answer: String,
    #[serde(default)]
    pub citations: Vec<u64>,
}

pub async fn ask(meeting: &Meeting, question: &str) -> Result<Answer, String> {
    if meeting.demo {
        let question = question.to_lowercase();
        let answer = if question.contains("pric") {
            Answer { answer: "Pilot pricing will stay flat until the team reviews the first round of feedback.".into(), citations: vec![5000] }
        } else if ["own", "action", "who", "due", "task"].iter().any(|term| question.contains(term)) {
            let actions = &meeting.notes.actions;
            Answer {
                answer: actions.iter().map(|item| format!("{} — {} ({})", item.owner, item.task, item.due)).collect::<Vec<_>>().join(" "),
                citations: actions.iter().map(|item| item.at_ms).collect(),
            }
        } else if ["launch", "pilot", "waitlist", "when", "review"].iter().any(|term| question.contains(term)) {
            Answer { answer: meeting.notes.summary.clone(), citations: vec![2540, 12950, 15500] }
        } else {
            Answer { answer: "The demo covers pilot scope, pricing, and follow-up tasks. Try asking about one of those topics.".into(), citations: Vec::new() }
        };
        return Ok(answer);
    }
    let request = owned(Request::post(&endpoint(&format!("/api/meetings/{}/ask", segment(&meeting.id))))).await?
        .json(&serde_json::json!({ "question": question })).map_err(|error| error.to_string())?;
    check(request.send().await).await?.json().await.map_err(|_| "The answer could not be read.".into())
}

pub async fn retry_notes(id: &str) -> Result<Meeting, String> {
    let request = owned(Request::post(&endpoint(&format!("/api/meetings/{}/notes/retry", segment(id))))).await?;
    let response = request.send().await.map_err(|_| "The notes service could not be reached.".to_owned())?;
    if response.status() == 502 {
        return Err("Notes generation failed again. The transcript is still saved.".into());
    }
    check(Ok(response)).await?.json().await.map_err(|_| "The meeting could not be read.".into())
}

pub async fn copy(text: &str) -> Result<(), String> {
    wasm_bindgen_futures::JsFuture::from(leptos::window().navigator().clipboard().write_text(text))
        .await.map(|_| ()).map_err(|_| "Clipboard access is unavailable.".into())
}

pub async fn send_webhook(url: &str, meeting: &Meeting) -> Result<(), String> {
    let parsed = web_sys::Url::new(url).map_err(|_| "Enter a valid HTTPS webhook URL.".to_owned())?;
    if parsed.protocol() != "https:" || !parsed.username().is_empty() || !parsed.password().is_empty() {
        return Err("Enter an HTTPS webhook URL without embedded credentials.".into());
    }
    let actions = meeting.notes.actions.iter().filter(|item| item.confirmed && !item.owner.trim().is_empty()).collect::<Vec<_>>();
    if actions.is_empty() {
        return Err("Review and confirm at least one task before sending.".into());
    }
    let request = Request::post(url).credentials(RequestCredentials::Omit)
        .json(&serde_json::json!({ "title": meeting.title, "actions": actions }))
        .map_err(|error| error.to_string())?;
    let response = request.send().await.map_err(|_| "The webhook could not be reached. It must accept requests from this site.".to_owned())?;
    if response.ok() {
        Ok(())
    } else {
        Err(format!("The webhook returned HTTP {}.", response.status()))
    }
}
