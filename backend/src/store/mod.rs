pub mod firestore;
pub mod memory;

use crate::{config::StoreMode, models::{CompleteMeeting, Highlight, Meeting, Share, Utterance}};
use anyhow::Result;
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};

#[async_trait]
pub trait Store: Send + Sync + 'static {
    async fn info(&self, id: &str) -> Result<Option<Meeting>>;
    async fn list(&self, owner: &str) -> Result<Vec<Meeting>>;
    async fn meeting(&self, id: &str) -> Result<Option<CompleteMeeting>>;
    async fn create(&self, meeting: &Meeting) -> Result<()>;
    async fn update(&self, meeting: &Meeting) -> Result<()>;
    async fn finals(&self, id: &str, rows: &[Utterance]) -> Result<()>;
    async fn highlight(&self, id: &str, item: &Highlight) -> Result<()>;
    async fn share(&self, id: &str) -> Result<Option<String>>;
    async fn revoke(&self, id: &str) -> Result<bool>;
    async fn read_share(&self, token: &str) -> Result<Option<Share>>;
}

pub async fn start(mode: &StoreMode) -> Result<Arc<dyn Store>> {
    match mode {
        StoreMode::Memory => Ok(Arc::new(memory::Memory::default())),
        StoreMode::Firestore { project, credentials } => {
            Ok(Arc::new(firestore::Firestore::connect(project, credentials.clone()).await?))
        }
    }
}

pub enum Write {
    Create(Box<Meeting>),
    Update(Box<Meeting>),
    Finals(Vec<Utterance>),
    Highlight(Highlight),
    Barrier(oneshot::Sender<()>),
}

pub fn writer(store: Arc<dyn Store>, id: String) -> mpsc::UnboundedSender<Write> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(job) = rx.recv().await {
            if let Write::Barrier(done) = job {
                let _ = done.send(());
                continue;
            }
            let mut delay = Duration::from_millis(250);
            loop {
                let result = match &job {
                    Write::Create(meeting) => store.create(meeting).await,
                    Write::Update(meeting) => store.update(meeting).await,
                    Write::Finals(rows) => store.finals(&id, rows).await,
                    Write::Highlight(item) => store.highlight(&id, item).await,
                    Write::Barrier(_) => unreachable!(),
                };
                if result.is_ok() { break; }
                tracing::warn!(meeting = %id, retry_ms = delay.as_millis() as u64, "storage write failed; the queued write will be retried");
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(15));
            }
        }
    });
    tx
}

pub async fn flush(tx: &mpsc::UnboundedSender<Write>) -> Result<()> {
    let (done, wait) = oneshot::channel();
    tx.send(Write::Barrier(done)).map_err(|_| anyhow::anyhow!("Meeting writer unavailable"))?;
    wait.await?;
    Ok(())
}
