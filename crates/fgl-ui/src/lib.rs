use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UiState {
    pub episode_id: Option<String>,
    pub queue_version: u64,
    pub recording: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Episode {
    pub id: String,
    pub number: i64,
    pub title: String,
    pub description: String,
    pub state: String,
    #[serde(default)]
    pub scheduled_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Invitation {
    #[serde(default)]
    pub id: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub slot_label: String,
    #[serde(default)]
    pub designation: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub biography: String,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub uses: i64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub profile_object_key: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct QueueEntry {
    pub id: String,
    pub episode_id: String,
    pub name: String,
    #[serde(default)]
    pub startup: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub description: String,
    pub state: String,
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}
