//! Serializable UI state shared with the Dioxus/WASM frontend.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UiState {
    pub episode_id: Option<String>,
    pub queue_version: u64,
    pub recording: bool,
    pub connected: bool,
}
