use crate::{models::{self, Answer, Status}, router::App};
use anyhow::Result;
use axum::{
    body::Body, extract::{Path, State}, http::{header, HeaderMap, StatusCode},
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

pub async fn owner(State(app): State<App>, Path(id): Path<String>) -> std::result::Result<Json<Value>, ApiError> {
    if !models::valid_id(&id) { return Err(missing()); }
    let meeting = data(app.store.meeting(&id).await)?.ok_or_else(missing)?;
    Ok(Json(meeting.payload(None)))
}

pub async fn create_share(State(app): State<App>, Path(id): Path<String>) -> std::result::Result<Json<Value>, ApiError> {
    if !models::valid_id(&id) { return Err(missing()); }
    let token = data(app.store.share(&id).await)?.ok_or_else(missing)?;
    let url = format!("{}/s/{token}", app.primary_origin);
    Ok(Json(json!({ "token":token, "url":url })))
}

pub async fn revoke(State(app): State<App>, Path(id): Path<String>) -> std::result::Result<StatusCode, ApiError> {
    if !models::valid_id(&id) || !data(app.store.revoke(&id).await)? { return Err(missing()); }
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

pub async fn ask(State(app): State<App>, Path(id): Path<String>, headers: HeaderMap, Json(input): Json<Question>) -> std::result::Result<Response, ApiError> {
    let question = input.question.trim();
    if question.is_empty() || question.chars().count() > 1000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Enter a question of 1 to 1000 characters"));
    }
    if !models::valid_id(&id) { return Err(missing()); }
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

pub async fn retry(State(app): State<App>, Path(id): Path<String>) -> std::result::Result<Json<Value>, ApiError> {
    if !models::valid_id(&id) { return Err(missing()); }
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
