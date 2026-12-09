use crate::{config::{Config, StoreMode}, notes::NotesService, router::{self, App}, store, stt::SttRouter};
use anyhow::{bail, Context, Result};
use std::{sync::{atomic::{AtomicBool, Ordering}, Arc}, time::Duration};
use tokio::net::TcpListener;

pub async fn run(config: Config) -> Result<()> {
    let (store, stt) = tokio::try_join!(
        async { tokio::time::timeout(Duration::from_secs(25), store::start(&config.store)).await.context("Firestore readiness check timed out")? },
        SttRouter::load(&config),
    )?;
    let notes = NotesService::new(config.llm.clone())?;
    let copilot = crate::copilot::Copilot::new(config.sarvam.as_ref().map(|sarvam| sarvam.key.clone()))?;
    tracing::info!(
        models = if config.mock { "mock mode" } else { "Sherpa models loaded and warmed" },
        database = match config.store { StoreMode::Memory => "memory ready", StoreMode::Firestore { .. } => "Firestore reachable" },
        sarvam = if config.sarvam.is_some() { "key configured" } else if config.force_fallback { "disabled for fallback test" } else { "mock mode" },
        llm = if config.llm.is_some() { "key configured" } else { "mock mode" },
        "boot checklist"
    );
    let ready = Arc::new(AtomicBool::new(config.tunnel_url.is_none()));
    let auth = config.firebase_auth.map(|(project, key)| crate::auth::Auth::new(project, key)).transpose()?;
    let app = App {
        store, stt, notes, copilot, auth, edits: Default::default(), rooms: Default::default(), origins: Arc::new(config.origins),
        primary_origin: config.primary_origin, ready: ready.clone(),
    };
    let listener = TcpListener::bind(config.bind).await.with_context(|| format!("Could not bind {}", config.bind))?;
    tracing::info!(address = %config.bind, "RECAP backend listening");
    let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(async move {
        axum::serve(listener, router::build(app)).with_graceful_shutdown(async { let _ = stopped.await; }).await
    });
    if let Some(tunnel) = config.tunnel_url {
        let health = tunnel.join("/health")?;
        let client = reqwest::Client::builder().timeout(Duration::from_secs(6))
            .redirect(reqwest::redirect::Policy::none()).build()?;
        let mut accessible = false;
        for _ in 0..5 {
            if client.get(health.clone()).send().await.is_ok_and(|response| {
                response.headers().get("x-recap-health").is_some_and(|value| value == "1")
            }) {
                accessible = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        if !accessible {
            let _ = shutdown.send(());
            bail!("TUNNEL_URL did not reach this backend's /health. Start the named tunnel first or unset TUNNEL_URL for a Quick Tunnel.");
        }
        tracing::info!("configured tunnel reaches RECAP /health");
        ready.store(true, Ordering::Release);
    }
    tokio::select! {
        result = &mut server => result??,
        _ = tokio::signal::ctrl_c() => {
            let _ = shutdown.send(());
            let _ = tokio::time::timeout(Duration::from_secs(10), &mut server).await;
        }
    }
    Ok(())
}
