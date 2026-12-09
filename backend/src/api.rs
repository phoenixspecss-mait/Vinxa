use crate::{auth::Account, models::{self, Answer, Meeting, Status}, router::App};
use anyhow::Result;
use axum::{
    body::Body, extract::{Path, State}, http::{header, HeaderMap, StatusCode}, Extension,
    response::{IntoResponse, Response}, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;

pub struct ApiError(StatusCode, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"message": self.1}))).into_response()
    }
}

fn missing() -> ApiError { ApiError(StatusCode::NOT_FOUND, "Meeting or link not found") }

fn data<T>(result: Result<T>) -> std::result::Result<T, ApiError> {
    result.map_err(|_| ApiError(StatusCode::SERVICE_UNAVAILABLE, "Meeting storage is temporarily unavailable"))
}

pub async fn authorized(app: &App, id: &str, account: &Account) -> Result<Meeting, ApiError> {
    if !models::valid_id(id) { return Err(missing()); }
    let meeting = data(app.store.info(id).await)?.ok_or_else(missing)?;
    if meeting.owner_uid != account.0 { return Err(missing()); }
    Ok(meeting)
}

pub async fn history(State(app): State<App>, Extension(account): Extension<Account>) -> Result<Json<Value>, ApiError> {
    let uid = account.0.as_deref().ok_or(ApiError(StatusCode::UNAUTHORIZED, "Sign in to view meeting history"))?;
    let meetings = data(app.store.list(uid).await)?;
    Ok(Json(json!(meetings.into_iter().filter(|meeting| meeting.status != Status::Live).map(|meeting| {
        models::CompleteMeeting { meeting, utterances: Vec::new(), highlights: Vec::new() }.payload(None)
    }).collect::<Vec<_>>())))
}

pub async fn session(Extension(account): Extension<Account>) -> Result<Json<Value>, ApiError> {
    let uid = account.0.ok_or(ApiError(StatusCode::UNAUTHORIZED, "Private recording is unavailable"))?;
    Ok(Json(json!({ "uid":uid })))
}

pub async fn owner(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    authorized(&app, &id, &account).await?;
    let meeting = data(app.store.meeting(&id).await)?.ok_or_else(missing)?;
    Ok(Json(meeting.payload(None)))
}

pub async fn create_share(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    authorized(&app, &id, &account).await?;
    let token = data(app.store.share(&id).await)?.ok_or_else(missing)?;
    let url = format!("{}/s/{token}", app.primary_origin);
    Ok(Json(json!({ "token":token, "url":url })))
}

pub async fn revoke(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    authorized(&app, &id, &account).await?;
    if !data(app.store.revoke(&id).await)? { return Err(missing()); }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn shared(State(app): State<App>, Path(token): Path<String>) -> std::result::Result<Json<Value>, ApiError> {
    if token.len() != 32 || !models::valid_id(&token) { return Err(missing()); }
    let share = data(app.store.read_share(&token).await)?.ok_or_else(missing)?;
    let meeting = data(app.store.meeting(&share.meeting_id).await)?.ok_or_else(missing)?;
    if meeting.meeting.share_token.as_deref() != Some(&token) { return Err(missing()); }
    Ok(Json(meeting.payload(Some(&token))))
}

#[derive(Deserialize)]
pub struct Question { question: String }

pub async fn ask(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>, headers: HeaderMap, Json(input): Json<Question>) -> Result<Response, ApiError> {
    let question = input.question.trim();
    if question.is_empty() || question.chars().count() > 1000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Enter a question of 1 to 1000 characters"));
    }
    authorized(&app, &id, &account).await?;
    let meeting = data(app.store.meeting(&id).await)?.ok_or_else(missing)?;
    let answer = app.notes.ask(&meeting.meeting, &meeting.utterances, question).await
        .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "The notes service could not answer this question"))?;
    let preferred = headers.get(header::ACCEPT).and_then(|accept| accept.to_str().ok()).unwrap_or_default();
    if preferred.contains("application/x-ndjson") { return Ok(stream(answer, false)); }
    if preferred.contains("text/event-stream") { return Ok(stream(answer, true)); }
    Ok(Json(answer).into_response())
}

fn stream(answer: Answer, sse: bool) -> Response {
    let stream = async_stream::stream! {
        let frame = move |event: &str, value: Value| if sse {
            format!("event: {event}\ndata: {value}\n\n")
        } else {
            format!("{value}\n")
        };
        let mut fragment = String::new();
        for part in answer.answer.split_inclusive(char::is_whitespace) {
            fragment.push_str(part);
            if fragment.len() >= 48 {
                yield Ok::<_, Infallible>(frame("delta", json!({"type":"delta","text":std::mem::take(&mut fragment)})));
                tokio::task::yield_now().await;
            }
        }
        if !fragment.is_empty() { yield Ok(frame("delta", json!({"type":"delta", "text":fragment}))); }
        let citations = answer.citations.iter().map(|at_ms| json!({"at_ms":at_ms})).collect::<Vec<_>>();
        yield Ok(frame("done", json!({"type":"done","citations":citations})));
    };
    let typ = if sse { "text/event-stream" } else { "application/x-ndjson" };
    ([ (header::CONTENT_TYPE, typ), (header::CACHE_CONTROL, "no-store, no-transform") ], Body::from_stream(stream)).into_response()
}

pub async fn retry(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    authorized(&app, &id, &account).await?;
    let mut entry = data(app.store.meeting(&id).await)?.ok_or_else(missing)?;
    if entry.meeting.status == Status::Live { return Err(ApiError(StatusCode::CONFLICT, "Stop the recording first")); }
    if entry.meeting.status != Status::Ready {
        let notes = app.notes.notes(&entry.meeting, &entry.utterances).await
            .map_err(|cause| {
                tracing::warn!(%cause, "Notes retry failed");
                ApiError(StatusCode::BAD_GATEWAY, "Notes generation failed; the transcript is still saved")
            })?;
        entry.meeting.notes = Some(notes);
        entry.meeting.status = Status::Ready;
        data(app.store.update(&entry.meeting).await)?;
    }
    Ok(Json(entry.payload(None)))
}

#[derive(Deserialize)]
pub struct Review {
    title: Option<String>,
    speakers: Option<std::collections::BTreeMap<usize, String>>,
    action: Option<ActionReview>,
}

#[derive(Deserialize)]
struct ActionReview {
    index: usize,
    owner: Option<String>,
    due: Option<String>,
    confirmed: Option<bool>,
    done: Option<bool>,
}

pub async fn review(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>, Json(input): Json<Review>) -> Result<StatusCode, ApiError> {
    let _guard = app.edits.lock().await;
    let mut meeting = authorized(&app, &id, &account).await?;
    if meeting.status != Status::Ready {
        return Err(ApiError(StatusCode::CONFLICT, "Finish generating notes before editing"));
    }
    if let Some(title) = input.title {
        meeting.title = title.trim().chars().take(130).collect();
        if meeting.title.is_empty() { meeting.title = "Untitled meeting".into(); }
    }
    if let Some(names) = input.speakers {
        for (index, name) in names {
            let name = name.trim();
            if name.is_empty() { continue; }
            let id = format!("spk_{index}");
            let Some(speaker) = meeting.speakers.iter_mut().find(|speaker| speaker.id == id) else { continue };
            let previous = std::mem::replace(&mut speaker.name, name.chars().take(100).collect());
            if let Some(notes) = &mut meeting.notes {
                for task in notes.actions.iter_mut().filter(|task| task.owner == previous) {
                    task.owner = speaker.name.clone();
                }
            }
        }
    }
    if let Some(change) = input.action {
        let action = meeting.notes.as_mut().and_then(|notes| notes.actions.get_mut(change.index)).ok_or_else(missing)?;
        if let Some(owner) = change.owner { action.owner = owner.trim().chars().take(100).collect(); }
        if let Some(due) = change.due { action.due = due.trim().chars().take(100).collect(); }
        if let Some(confirmed) = change.confirmed {
            if confirmed && action.owner.is_empty() {
                return Err(ApiError(StatusCode::BAD_REQUEST, "Choose an owner before confirming the task"));
            }
            action.confirmed = confirmed;
        }
        if let Some(done) = change.done { action.done = done; }
    }
    data(app.store.update(&meeting).await)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn send_task(State(app): State<App>, Extension(account): Extension<Account>, Path((id, index)): Path<(String, usize)>, Json(target): Json<crate::copilot::Target>) -> Result<Json<Value>, ApiError> {
    let _guard = app.edits.lock().await;
    let meeting = authorized(&app, &id, &account).await?;
    let task = meeting.notes.as_ref().and_then(|notes| notes.actions.get(index))
        .filter(|task| task.confirmed && !task.owner.is_empty())
        .ok_or(ApiError(StatusCode::CONFLICT, "Confirm the task and its owner first"))?;
    drop(_guard);
    let issue = app.copilot.export(task, &meeting.title, target).await
        .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "Task tracker rejected the request. Check the destination, permissions, and fields."))?;
    Ok(Json(json!({"id":issue})))
}

#[derive(Deserialize)]
pub struct Dub {
    language: String,
    index: usize,
}

pub async fn dub(State(app): State<App>, Extension(account): Extension<Account>, Path(id): Path<String>, Json(input): Json<Dub>) -> Result<Json<Value>, ApiError> {
    authorized(&app, &id, &account).await?;
    let meeting = data(app.store.meeting(&id).await)?.ok_or_else(missing)?;
    if meeting.utterances.is_empty() || meeting.meeting.status != Status::Ready {
        return Err(ApiError(StatusCode::CONFLICT, "A completed transcript is required for dubbing"));
    }
    let (audio, total) = app.copilot.dub(&meeting.utterances, &input.language, input.index).await
        .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "Could not create this part of the dub"))?;
    Ok(Json(json!({"audio":audio,"total":total})))
}
