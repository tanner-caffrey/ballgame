use serde::Deserialize;
use std::fs;
use std::path::Path;

use crate::state::PlayerAction;

/// Configuration loaded from a team YAML file.
#[derive(Debug, Clone, Deserialize)]
pub struct TeamConfig {
    pub name: String,
    pub color: String,
    pub agent: AgentConfig,
    pub adapter: AdapterConfig,
    /// Optional relative path to a roster YAML file.
    /// If absent, a default roster is generated.
    #[serde(default)]
    pub roster: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentConfig {
    /// "heuristic", "random", "external" (future)
    #[serde(rename = "type")]
    pub agent_type: String,
    /// For external agents: WebSocket URL to connect to (future)
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AdapterConfig {
    /// "passthrough" for now; future: "json", "tensor", "text"
    #[serde(rename = "type")]
    pub adapter_type: String,
}

impl TeamConfig {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, Box<dyn std::error::Error>> {
        let contents = fs::read_to_string(path.as_ref())?;
        let config: TeamConfig = serde_yaml::from_str(&contents)?;
        Ok(config)
    }
}

/// Per-team adapter — sits between the engine and the agent connection.
/// Transforms state before sending to the agent, and validates/transforms
/// actions received from the agent before they reach the engine.
///
/// Currently a passthrough stub. Future implementations will handle:
/// - Intellect-based field-of-view filtering
/// - Positional noise injection
/// - Format transforms (JSON → tensor, natural language, etc.)
/// - Energy budget validation
/// - Kick cone validation
pub struct TeamAdapter {
    pub config: TeamConfig,
}

impl TeamAdapter {
    pub fn new(config: TeamConfig) -> Self {
        Self { config }
    }

    /// Transform the full game state JSON before sending to this team's agent.
    /// Passthrough for now — future: filter/noise based on config.
    pub fn transform_state(&self, state_json: &str) -> String {
        // TODO: apply intellect-based visibility filtering
        // TODO: inject positional noise based on config.adapter
        // TODO: convert format (json → tensor, text, etc.)
        state_json.to_string()
    }

    /// Validate and transform actions received from this team's agent.
    /// Passthrough for now — future: energy budget, cone validation, etc.
    pub fn validate_actions(&self, actions: Vec<PlayerAction>) -> Vec<PlayerAction> {
        // TODO: filter actions exceeding energy budget
        // TODO: validate kick cone (adjacent vs same-cell rules)
        // TODO: apply coordination stat (accuracy/drift)
        actions
    }
}
