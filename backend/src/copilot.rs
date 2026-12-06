use crate::models::{Action, Utterance};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

#[derive(Clone)]
pub struct Copilot {
    client: reqwest::Client,
    speech_key: Option<String>,
}

#[derive(Deserialize)]
pub struct Target {
    pub platform: String,
    pub site: String,
    pub project: String,
    pub account: String,
    pub token: String,
    pub assignee: String,
}

impl Copilot {
    pub fn new(speech_key: Option<String>) -> Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(35))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            speech_key,
        })
    }

    pub async fn export(&self, task: &Action, title: &str, target: Target) -> Result<String> {
        let mut project = target.project.trim();
        let site = target.site.trim();
        ensure!(!project.is_empty() && project.len() <= 160 && simple_label(site), "Invalid destination");
        ensure!(!target.token.trim().is_empty() && target.token.len() <= 4096, "Invalid token");
        let iso_date = chrono::NaiveDate::parse_from_str(&task.due, "%Y-%m-%d").ok()
            .map(|date| date.format("%Y-%m-%d").to_string());
        let title = format!("Meeting: {title}\nOwner: {}\nDeadline: {}",
            task.owner, if task.due.is_empty() { "unspecified" } else { &task.due });
        let summary: String = task.task.chars().take(250).collect();
        let (request, id_field) = match target.platform.as_str() {
            "jira" => {
                ensure!(simple_label(project) && !target.account.trim().is_empty(), "Invalid Jira project or account");
                let url = format!("https://{site}.atlassian.net/rest/api/3/issue");
                let mut fields = json!({
                    "project": {"key": project},
                    "issuetype": {"name": "Task"},
                    "summary": summary,
                    "description": {"type": "doc", "version": 1, "content": title.lines().map(|line| {
                        json!({"type":"paragraph", "content":[{"type":"text", "text":line}]})
                    }).collect::<Vec<_>>()}
                });
                if let Some(date) = iso_date { fields["duedate"] = json!(date); }
                if !target.assignee.trim().is_empty() {
                    fields["assignee"] = json!({ "accountId": target.assignee.trim() });
                }
                (self.client.post(url).basic_auth(target.account.trim(), Some(target.token.trim())).json(&json!({"fields": fields})), "key")
            }
            "azure" => {
                project = project.trim_matches('/');
                ensure!(!matches!(project, "" | "." | ".."), "Invalid Azure project");
                let mut url = Url::parse("https://dev.azure.com")?;
                url.path_segments_mut().map_err(|_| anyhow::anyhow!("Invalid Azure URL"))?
                    .extend([site, project, "_apis", "wit", "workitems", "$Task"]);
                url.query_pairs_mut().append_pair("api-version", "7.1");
                let description = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\n', "<br>");
                let mut fields = vec![
                    json!({"op":"add","path":"/fields/System.Title","value":summary}),
                    json!({"op":"add","path":"/fields/System.Description","value":description}),
                ];
                if !target.assignee.trim().is_empty() {
                    fields.push(json!({"op":"add","path":"/fields/System.AssignedTo","value":target.assignee.trim()}));
                }
                // Task processes vary in which deadline field they expose. The description
                // always preserves the agreed deadline.
                (self.client.post(url).basic_auth("", Some(target.token.trim()))
                    .json(&fields).header("content-type", "application/json-patch+json"), "id")
            }
            _ => anyhow::bail!("Unsupported task platform"),
        };
        let response: Value = request.send().await?.error_for_status()?.json().await?;
        response[id_field].as_str().map(str::to_owned)
            .or_else(|| response[id_field].as_u64().map(|id| id.to_string()))
            .context("Task tracker did not return an ID")
    }

    pub async fn dub(&self, rows: &[Utterance], language: &str, index: usize) -> Result<(String, usize)> {
        let key = self.speech_key.as_deref().context("Dubbing is not configured")?;
        ensure!(matches!(language, "en-IN" | "hi-IN" | "ta-IN" | "te-IN" | "bn-IN"), "Unsupported dub language");
        let transcript = rows.iter().map(|row| row.text.trim()).filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" ");
        let chunks = chunks(&transcript);
        let source = chunks.get(index).context("Dub segment not found")?;
        let translation: Value = self.request("translate", key, json!({
            "input": source,
            "source_language_code": "auto",
            "target_language_code": language,
            "model": "mayura:v1"
        })).await?;
        let spoken = translation["translated_text"].as_str().filter(|text| !text.trim().is_empty())
            .context("Translation returned no text")?;
        let audio: Value = self.request("text-to-speech", key, json!({
            "text": spoken,
            "language_code": language,
            "model": "bulbul:v3",
            "output_audio_codec": "wav",
            "speech_sample_rate": 16000
        })).await?;
        let encoded = audio["audios"][0].as_str().filter(|text| !text.is_empty()).context("Speech service returned no audio")?;
        Ok((encoded.to_owned(), chunks.len()))
    }

    async fn request(&self, path: &str, key: &str, data: Value) -> Result<Value> {
        Ok(self.client.post(format!("https://api.sarvam.ai/{path}")).header("api-subscription-key", key)
            .json(&data).send().await?.error_for_status()?.json().await?)
    }
}

fn simple_label(value: &str) -> bool {
    !value.is_empty() && value.len() <= 63 && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.as_bytes()[value.len() - 1].is_ascii_alphanumeric()
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn chunks(text: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut remaining = text.trim();
    while !remaining.is_empty() {
        let limit = remaining.char_indices().nth(650).map_or(remaining.len(), |(index, _)| index);
        let cut = if limit < remaining.len() {
            remaining[..limit].rfind(char::is_whitespace).filter(|index| *index > limit / 2).unwrap_or(limit)
        } else {
            limit
        };
        chunks.push(remaining[..cut].trim_end());
        remaining = remaining[cut..].trim_start();
    }
    chunks
}
