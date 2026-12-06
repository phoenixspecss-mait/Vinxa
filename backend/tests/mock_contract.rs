use anyhow::{Context, Result};
use axum::http::HeaderValue;
use futures_util::{SinkExt, StreamExt};
use recap_backend::{
    api,
    auth::Account,
    config::{Config, Models, StoreMode},
    notes::NotesService,
    models::{Lang, Meeting, Source},
    router::{self, App},
    store,
    stt::SttRouter,
};
use serde_json::{json, Value};
use std::{sync::{atomic::AtomicBool, Arc}, time::Duration};
use tokio::{net::TcpListener, time};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::test]
async fn private_meetings_are_scoped_to_their_account() -> Result<()> {
    let store = store::start(&StoreMode::Memory).await?;
    let mut meeting = Meeting::new("private-meeting".into(), Lang::En, Source::Tab, "mock".into());
    meeting.owner_uid = Some("recording-owner".into());
    store.create(&meeting).await?;
    let app = App {
        store, stt: SttRouter::load(&Config {
            bind: "127.0.0.1:0".parse()?,
            origins: Vec::new(),
            primary_origin: String::new(),
            tunnel_url: None,
            sarvam: None,
            llm: None,
            models: Models::from_env(),
            store: StoreMode::Memory,
            firebase_auth: None,
            mock: true,
            force_fallback: false,
        }).await?,
        notes: NotesService::new(None)?,
        copilot: recap_backend::copilot::Copilot::new(None)?,
        rooms: Default::default(),
        origins: Default::default(),
        primary_origin: String::new(),
        ready: Default::default(),
        auth: None,
        edits: Default::default(),
    };
    assert_eq!(app.store.list("recording-owner").await?.len(), 1);
    assert!(app.store.list("another-account").await?.is_empty());
    assert!(api::authorized(&app, &meeting.id, &Account(Some("recording-owner".into()))).await.is_ok());
    assert!(api::authorized(&app, &meeting.id, &Account(Some("another-account".into()))).await.is_err());
    assert!(api::authorized(&app, &meeting.id, &Account(None)).await.is_err());
    Ok(())
}

async fn mock_server() -> Result<(String, tokio::task::JoinHandle<()>)> {
    let origin = HeaderValue::from_static("https://recap.example");
    let config = Config {
        bind: "127.0.0.1:0".parse()?, origins: vec![origin], primary_origin: "https://recap.example".into(),
        tunnel_url: None, sarvam: None, llm: None, models: Models::from_env(),
        store: StoreMode::Memory, firebase_auth: None, mock: true, force_fallback: false,
    };
    let listener = TcpListener::bind(config.bind).await?;
    let address = listener.local_addr()?;
    let app = App {
        store: store::start(&config.store).await?, stt: SttRouter::load(&config).await?,
        notes: NotesService::new(None)?, copilot: recap_backend::copilot::Copilot::new(None)?, auth: None, edits: Default::default(), rooms: Default::default(), origins: Arc::new(config.origins),
        primary_origin: config.primary_origin, ready: Arc::new(AtomicBool::new(true)),
    };
    let task = tokio::spawn(async move { let _ = axum::serve(listener, router::build(app)).await; });
    Ok((address.to_string(), task))
}

#[tokio::test]
async fn websocket_dialects_pause_notes_and_revocable_sharing() -> Result<()> {
    let (address, server) = mock_server().await?;
    let http = reqwest::Client::new();
    assert_eq!(http.get(format!("http://{address}/health")).send().await?.status(), 200);
    let blocked = http.get(format!("http://{address}/api/meetings/demo"))
        .header("origin", "https://unlisted.example").send().await?;
    assert_eq!(blocked.status(), 403);

    for compatibility in [false, true] {
        let (mut ws, _) = connect_async(format!("ws://{address}/ws")).await?;
        let mut start = json!({"type":"start","lang":"auto","source":"mic"});
        if compatibility {
            start["session_id"] = json!("browser-demo-session");
        }
        ws.send(Message::Text(start.to_string().into())).await?;
        let audio = Message::Binary(vec![0; 3200].into());
        for _ in 0..15 { ws.send(audio.clone()).await?; }
        ws.send(Message::Text(r#"{"type":"pause"}"#.into())).await?;
        for _ in 0..20 { ws.send(audio.clone()).await?; }
        ws.send(Message::Text(r#"{"type":"pause","paused":false}"#.into())).await?;
        for _ in 0..47 { ws.send(audio.clone()).await?; }
        ws.send(Message::Text(r#"{"type":"highlight","at_ms":0}"#.into())).await?;
        ws.send(Message::Text(r#"{"type":"stop"}"#.into())).await?;

        let mut partials = Vec::new();
        let mut finals = Vec::new();
        let notes = time::timeout(Duration::from_secs(8), async {
            while let Some(message) = ws.next().await {
                if let Message::Text(message) = message? {
                    let value: Value = serde_json::from_str(&message)?;
                    match value["type"].as_str() {
                        Some("partial") => partials.push(value),
                        Some("final") => finals.push(value),
                        Some("notes") => return Ok(value),
                        Some("error") => anyhow::bail!("Mock emitted an error: {}", value),
                        _ => {}
                    }
                }
            }
            anyhow::bail!("The socket closed before notes arrived")
        }).await??;

        assert_eq!(finals.len(), 2);
        assert!(finals.iter().all(|row| row["end_ms"].as_u64().unwrap() <= 6200));
        assert!(partials.iter().any(|row| row["utt_id"] == finals[0]["utt_id"]));
        assert_eq!(finals[0]["speaker"], if compatibility { json!(0) } else { json!("spk_0") });
        assert!(!notes["summary"].as_str().context("Missing summary")?.is_empty());
        let id = notes["meeting_id"].as_str().context("Missing meeting ID")?;
        let endpoint = format!("http://{address}/api/meetings/{id}");

        let saved: Value = http.get(&endpoint).send().await?.error_for_status()?.json().await?;
        assert_eq!(saved["duration_ms"], 6200);
        assert_eq!(saved["utterances"].as_array().unwrap().len(), 2);
        assert_eq!(saved["transcript"][0]["id"], finals[0]["utt_id"]);
        assert_eq!(saved["highlights"][0]["at_ms"], 0);
        let answer: Value = http.post(format!("{endpoint}/ask")).json(&json!({"question":"What about pilot pricing?"}))
            .send().await?.error_for_status()?.json().await?;
        assert!(answer["citations"].as_array().is_some());

        let share: Value = http.post(format!("{endpoint}/share")).send().await?.error_for_status()?.json().await?;
        let token = share["token"].as_str().context("Missing share token")?;
        assert_eq!(token.len(), 32);
        assert_eq!(share["url"], format!("https://recap.example/s/{token}"));
        let shared_url = format!("http://{address}/api/shared/{token}");
        let shared: Value = http.get(&shared_url).send().await?.error_for_status()?.json().await?;
        assert!(shared.get("provider").is_none());
        assert!(shared.get("source").is_none());
        assert_ne!(shared["id"], id);
        assert_eq!(http.delete(format!("{endpoint}/share")).send().await?.status(), 204);
        assert_eq!(http.get(&shared_url).send().await?.status(), 404);
        ws.close(None).await?;
    }
    server.abort();
    Ok(())
}
