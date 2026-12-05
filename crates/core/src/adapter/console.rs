//! Console input and output parsing.

use serde::{Deserialize, Serialize};

/// Server accepts commands on stdin.
pub trait ConsoleInput: Send + Sync {
    /// Commands offered as quick actions in the console UI.
    fn suggested_commands(&self) -> Vec<SuggestedCommand> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestedCommand {
    pub command: String,
    pub label_key: String,
}

/// Recognized events in server output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OutputEvent {
    PlayerJoined { name: String },
    PlayerLeft { name: String },
    Saved,
    Error { message: String },
}

pub trait OutputParser: Send + Sync {
    fn parse_line(&self, line: &str) -> Option<OutputEvent>;
}

/// Ability to pause world writes for a consistent backup (`save-off` style).
pub trait SaveControl: Send + Sync {
    /// Commands sent in order before copying files.
    fn freeze_commands(&self) -> Vec<String>;
    /// Output text that confirms the save completed.
    fn saved_marker(&self) -> String;
    /// Commands sent after copying, also on failure.
    fn thaw_commands(&self) -> Vec<String>;
}
