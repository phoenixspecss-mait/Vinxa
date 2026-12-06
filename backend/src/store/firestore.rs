use super::Store;
use crate::models::{self, CompleteMeeting, Highlight, Meeting, Share, Status, Utterance};
use ::firestore::{FirestoreDb, FirestoreDbOptions};
use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::json;
use std::path::PathBuf;
use tokio::sync::Mutex;

pub struct Firestore {
    db: FirestoreDb,
    share_gate: Mutex<()>,
}

impl Firestore {
    pub async fn connect(project: &str, credentials: PathBuf) -> Result<Self> {
        ensure!(credentials.is_file(), "GOOGLE_APPLICATION_CREDENTIALS must point to a service account JSON file");
        let db = FirestoreDb::with_options_service_account_key_file(FirestoreDbOptions::new(project.to_owned()), credentials)
            .await.context("Could not initialize the Firestore service account")?;
        db.fluent().select().from("meetings").limit(1).query().await
            .context("Could not read the Firestore meetings collection")?;
        Ok(Self { db, share_gate: Mutex::new(()) })
    }
}

#[async_trait]
impl Store for Firestore {
    async fn info(&self, id: &str) -> Result<Option<Meeting>> {
        let mut record: Option<Meeting> = self.db.fluent().select().by_id_in("meetings").obj().one(id).await?;
        if let Some(meeting) = record.as_mut() {
            meeting.id = id.into();
        }
        Ok(record)
    }

    async fn list(&self, owner: &str) -> Result<Vec<Meeting>> {
        let mut meetings: Vec<Meeting> = self.db.fluent().select().from("meetings")
            .filter(|query| query.field("owner_uid").eq(owner.to_owned()))
            .obj().query().await?;
        meetings.sort_by_key(|meeting| std::cmp::Reverse(meeting.created_at));
        Ok(meetings)
    }

    async fn meeting(&self, id: &str) -> Result<Option<CompleteMeeting>> {
        let Some(meeting) = self.info(id).await? else { return Ok(None) };
        let parent = self.db.parent_path("meetings", id)?;
        let utterances = self.db.fluent().select().from("utterances").parent(&parent)
            .order(|order| order.fields([order.field("start_ms").asc()])).obj().query();
        let highlights = self.db.fluent().select().from("highlights").parent(&parent)
            .order(|order| order.fields([order.field("at_ms").asc()])).obj().query();
        let (utterances, highlights) = tokio::try_join!(utterances, highlights)?;
        Ok(Some(CompleteMeeting { meeting, utterances, highlights }))
    }

    async fn create(&self, meeting: &Meeting) -> Result<()> {
        if let Some(current) = self.info(&meeting.id).await? {
            ensure!(current.created_at == meeting.created_at, "Meeting ID already exists");
        } else {
            let _: Meeting = self.db.fluent().insert().into("meetings").document_id(&meeting.id)
                .object(meeting).execute().await?;
        }
        Ok(())
    }

    async fn update(&self, meeting: &Meeting) -> Result<()> {
        let _: Meeting = self.db.fluent().update().fields([
            "title", "lang", "detected_language", "ended_at", "duration_ms",
            "status", "provider", "speakers", "notes",
        ]).in_col("meetings").document_id(&meeting.id).object(meeting).execute().await?;
        Ok(())
    }

    async fn finals(&self, id: &str, rows: &[Utterance]) -> Result<()> {
        let parent = self.db.parent_path("meetings", id)?;
        let writer = self.db.create_simple_batch_writer().await?;
        let mut batch = writer.new_batch();
        for row in rows {
            self.db.fluent().update().in_col("utterances").document_id(&row.utt_id)
                .parent(&parent).object(row).add_to_batch(&mut batch)?;
        }
        let response = batch.write().await?;
        ensure!(response.statuses.len() == rows.len() && response.statuses.iter().all(|status| status.code == 0),
            "Firestore did not confirm all transcript writes");
        Ok(())
    }

    async fn highlight(&self, id: &str, item: &Highlight) -> Result<()> {
        let _: Highlight = self.db.fluent().update().in_col("highlights").document_id(&item.id)
            .parent(self.db.parent_path("meetings", id)?).object(item)
            .execute().await?;
        Ok(())
    }

    async fn share(&self, id: &str) -> Result<Option<String>> {
        let _guard = self.share_gate.lock().await;
        let Some(meeting) = self.info(id).await? else { return Ok(None) };
        if meeting.status != Status::Ready { return Ok(None); }
        if let Some(token) = meeting.share_token { return Ok(Some(token)); }

        let token = models::share_token();
        let share = Share { meeting_id: id.into(), created_at: Utc::now(), revoked: false };
        let mut tx = self.db.begin_transaction().await?;
        self.db.fluent().update().in_col("shares").document_id(&token).object(&share).add_to_transaction(&mut tx)?;
        let field = json!({"share_token": token});
        self.db.fluent().update().fields(["share_token"]).in_col("meetings").document_id(id)
            .object(&field).add_to_transaction(&mut tx)?;
        tx.commit().await?;
        Ok(Some(token))
    }

    async fn revoke(&self, id: &str) -> Result<bool> {
        let _guard = self.share_gate.lock().await;
        let Some(meeting) = self.info(id).await? else { return Ok(false) };
        if let Some(token) = meeting.share_token {
            let mut tx = self.db.begin_transaction().await?;
            let share = json!({"revoked": true});
            self.db.fluent().update().fields(["revoked"]).in_col("shares").document_id(&token)
                .object(&share).add_to_transaction(&mut tx)?;
            let meeting = json!({"share_token": null});
            self.db.fluent().update().fields(["share_token"]).in_col("meetings").document_id(id)
                .object(&meeting).add_to_transaction(&mut tx)?;
            tx.commit().await?;
        }
        Ok(true)
    }

    async fn read_share(&self, token: &str) -> Result<Option<Share>> {
        let share: Option<Share> = self.db.fluent().select().by_id_in("shares").obj().one(token).await?;
        Ok(share.filter(|share| !share.revoked))
    }
}
