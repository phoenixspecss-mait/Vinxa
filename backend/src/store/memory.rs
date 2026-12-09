use super::Store;
use crate::models::{self, CompleteMeeting, Highlight, Meeting, Share, Status, Utterance};
use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use std::collections::HashMap;
use tokio::sync::RwLock;

#[derive(Default)]
pub struct Memory(RwLock<Data>);

#[derive(Default)]
struct Data {
    meetings: HashMap<String, Entry>,
    shares: HashMap<String, Share>,
}

struct Entry {
    meeting: Meeting,
    rows: HashMap<String, Utterance>,
    highlights: HashMap<String, Highlight>,
}

#[async_trait]
impl Store for Memory {
    async fn info(&self, id: &str) -> Result<Option<Meeting>> {
        Ok(self.0.read().await.meetings.get(id).map(|entry| entry.meeting.clone()))
    }

    async fn list(&self, owner: &str) -> Result<Vec<Meeting>> {
        let data = self.0.read().await;
        let mut meetings = data.meetings.values()
            .filter(|entry| entry.meeting.owner_uid.as_deref() == Some(owner))
            .map(|entry| entry.meeting.clone())
            .collect::<Vec<_>>();
        meetings.sort_by_key(|meeting| std::cmp::Reverse(meeting.created_at));
        Ok(meetings)
    }

    async fn meeting(&self, id: &str) -> Result<Option<CompleteMeeting>> {
        let data = self.0.read().await;
        let Some(entry) = data.meetings.get(id) else { return Ok(None) };
        let mut utterances: Vec<_> = entry.rows.values().cloned().collect();
        let mut highlights: Vec<_> = entry.highlights.values().cloned().collect();
        utterances.sort_by_key(|row| (row.start_ms, row.end_ms));
        highlights.sort_by_key(|row| row.at_ms);
        Ok(Some(CompleteMeeting { meeting: entry.meeting.clone(), utterances, highlights }))
    }

    async fn create(&self, meeting: &Meeting) -> Result<()> {
        let mut data = self.0.write().await;
        let entry = data.meetings.entry(meeting.id.clone()).or_insert_with(|| Entry {
            meeting: meeting.clone(), rows: HashMap::new(), highlights: HashMap::new(),
        });
        ensure!(entry.meeting.created_at == meeting.created_at, "Meeting ID already exists");
        Ok(())
    }

    async fn update(&self, meeting: &Meeting) -> Result<()> {
        let mut data = self.0.write().await;
        let entry = data.meetings.get_mut(&meeting.id).context("Unknown meeting")?;
        let share = entry.meeting.share_token.take();
        entry.meeting = meeting.clone();
        entry.meeting.share_token = share;
        Ok(())
    }

    async fn finals(&self, id: &str, rows: &[Utterance]) -> Result<()> {
        let mut data = self.0.write().await;
        let entry = data.meetings.get_mut(id).context("Unknown meeting")?;
        entry.rows.extend(rows.iter().cloned().map(|row| (row.utt_id.clone(), row)));
        Ok(())
    }

    async fn highlight(&self, id: &str, item: &Highlight) -> Result<()> {
        let mut data = self.0.write().await;
        data.meetings.get_mut(id).context("Unknown meeting")?.highlights.insert(item.id.clone(), item.clone());
        Ok(())
    }

    async fn share(&self, id: &str) -> Result<Option<String>> {
        let mut data = self.0.write().await;
        let Some(entry) = data.meetings.get_mut(id) else { return Ok(None) };
        if entry.meeting.status != Status::Ready { return Ok(None); }
        if let Some(token) = entry.meeting.share_token.as_ref() {
            return Ok(Some(token.clone()));
        }
        let token = models::share_token();
        entry.meeting.share_token = Some(token.clone());
        data.shares.insert(token.clone(), Share { meeting_id: id.into(), created_at: Utc::now(), revoked: false });
        Ok(Some(token))
    }

    async fn revoke(&self, id: &str) -> Result<bool> {
        let mut data = self.0.write().await;
        let Some(entry) = data.meetings.get_mut(id) else { return Ok(false) };
        if let Some(token) = entry.meeting.share_token.take() {
            if let Some(share) = data.shares.get_mut(&token) {
                share.revoked = true;
            }
        }
        Ok(true)
    }

    async fn read_share(&self, token: &str) -> Result<Option<Share>> {
        Ok(self.0.read().await.shares.get(token).cloned().filter(|share| !share.revoked))
    }
}
