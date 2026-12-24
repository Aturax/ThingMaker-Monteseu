//! Whether a team member can start with the configuration saved for it.
//!
//! One answer, asked wherever a member is listed or chosen: the orchestrator's
//! `list_workers`, job routing, a queued job waking up, a retry after a quota
//! refusal, the quota picker and the host's own launch.
//!
//! [`start_block`] is the part that needs nothing but the member itself. The
//! host adds what depends on this computer and on the workspace in
//! [`WorkerLauncher::can_start`](super::jobs::WorkerLauncher::can_start).

use crate::agents::Provider;
use crate::integrations::member_resources::ResourceSelection;

/// The first Antigravity CLI whose stream-json mode ThingMaker has checked to
/// load exactly the resources of a private home.
pub const GEMINI_RESOURCES_MIN_VERSION: &str = "1.6.3";

/// Why a member cannot start. Typed so callers can tell the cases apart; each
/// reads as one sentence, for the person and for the orchestrator model.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartBlock {
    /// The member carries Custom resources (even an empty selection) and its
    /// harness cannot load a per-member selection.
    ProviderUnsupported { provider: Provider },
    /// Gemini with Custom resources anywhere but Windows.
    PlatformUnsupported,
    /// `agy` is older than [`GEMINI_RESOURCES_MIN_VERSION`], or did not say.
    CliTooOld { version: Option<String> },
    /// Only the account `agy` itself is signed in to keeps its login apart
    /// from the home folder the resources go in.
    ExtraAccountUnsupported,
    /// An ordinary session, not a team worker.
    DirectSessionUnsupported,
    /// A worker's saved conversation, to reopen or copy: its private home is gone.
    ReopenUnsupported,
    /// The workspace, or a folder above it, brings resources `agy` loads
    /// whatever its home says.
    WorkspaceDefines { path: String },
    /// A folder `agy` would read could not be read, so what it adds is unknown.
    WorkspaceUnreadable { path: String },
    /// A selected resource is gone or cannot be used.
    ResourceUnavailable { reason: String },
    /// A selected resource that belongs to another provider's own program.
    ResourceProviderOnly { name: String, provider: Provider },
    /// A selected MCP server over a transport `agy` does not speak.
    TransportUnsupported { name: String, transport: String },
    /// Antigravity's isolation is still being checked on this computer.
    EnvironmentCheckPending,
    /// The check could not be carried through (it took too long, or the program
    /// did not start), which says nothing about `agy`: it is asked again.
    EnvironmentCheckUnfinished { reason: String },
    /// The check ran and `agy` did not load exactly what it was given.
    EnvironmentCheckFailed { reason: String },
}

impl StartBlock {
    /// Whether it may be gone in a moment with nobody changing anything.
    pub fn is_temporary(&self) -> bool {
        matches!(self, Self::EnvironmentCheckPending | Self::EnvironmentCheckUnfinished { .. })
    }

    pub fn reason(&self) -> String {
        match self {
            Self::ProviderUnsupported { .. } => "Custom member resources require Claude Code, Codex or Gemini. Switch provider or restore inherited resources.".into(),
            Self::PlatformUnsupported => "Gemini can use custom member resources only on Windows for now.".into(),
            Self::CliTooOld { version: Some(version) } => format!("Gemini needs Antigravity CLI {GEMINI_RESOURCES_MIN_VERSION} or later for custom member resources, and this computer has {version}."),
            Self::CliTooOld { version: None } => format!("Gemini needs Antigravity CLI {GEMINI_RESOURCES_MIN_VERSION} or later for custom member resources, and its version could not be read."),
            Self::ExtraAccountUnsupported => "Gemini can use custom member resources only on the default Antigravity account.".into(),
            Self::DirectSessionUnsupported => "Gemini can use custom resources only as a team worker, not in a session of its own.".into(),
            Self::ReopenUnsupported => "The conversation of a Gemini worker with custom resources cannot be reopened or forked. Delegate a new job instead.".into(),
            Self::WorkspaceDefines { path } => format!("Gemini would also load the project's own configuration in {path}, which custom member resources cannot leave out."),
            Self::WorkspaceUnreadable { path } => format!("ThingMaker could not read {path}, so it cannot tell which project resources Gemini would load."),
            Self::ResourceUnavailable { reason } => reason.clone(),
            Self::ResourceProviderOnly { name, provider } => format!("The selected resource {name} works only in {}.", provider.label()),
            Self::TransportUnsupported { name, transport } => format!("Gemini cannot connect to the selected MCP server {name} because it uses {transport}."),
            Self::EnvironmentCheckPending => "ThingMaker is still checking that Gemini loads only the selected resources. Try again in a few seconds.".into(),
            Self::EnvironmentCheckUnfinished { reason } => format!("ThingMaker could not finish checking that Gemini loads only the selected resources, and will try again: {reason}."),
            Self::EnvironmentCheckFailed { reason } => format!("ThingMaker could not confirm that Gemini loads only the selected resources: {reason}."),
        }
    }
}

/// `None` when nothing about the member itself stops it. A member that
/// inherits its resources (`None`) always can start. `account` is the one the
/// member resolves to; absent, it is the provider's default.
pub fn start_block(provider: Provider, model: Option<&str>, account: Option<&str>, selection: Option<&ResourceSelection>) -> Option<StartBlock> {
    selection?;
    // A local model runs through the harness it was set up for.
    let harness = if provider == Provider::Local { model.and_then(crate::agents::local::agent_harness).unwrap_or(provider) } else { provider };
    match harness {
        Provider::Claude | Provider::Codex => None,
        Provider::Gemini if !cfg!(windows) => Some(StartBlock::PlatformUnsupported),
        Provider::Gemini if account.is_some_and(|id| id != crate::agents::accounts::DEFAULT_ACCOUNT) => Some(StartBlock::ExtraAccountUnsupported),
        Provider::Gemini => None,
        _ => Some(StartBlock::ProviderUnsupported { provider }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_resources_always_start() {
        for provider in [Provider::Claude, Provider::Codex, Provider::Gemini, Provider::Local] {
            assert_eq!(start_block(provider, None, Some("work"), None), None, "{provider:?}");
        }
    }

    #[test]
    fn custom_resources_need_a_harness_that_can_load_them() {
        let custom = ResourceSelection::default();
        assert_eq!(start_block(Provider::Claude, None, Some("work"), Some(&custom)), None);
        assert_eq!(start_block(Provider::Codex, None, None, Some(&custom)), None);
        // An empty selection is still Custom: it means "nothing optional".
        assert_eq!(start_block(Provider::Local, None, None, Some(&custom)), Some(StartBlock::ProviderUnsupported { provider: Provider::Local }));
        let gemini = |account| start_block(Provider::Gemini, None, account, Some(&custom));
        if cfg!(windows) {
            assert_eq!(gemini(None), None);
            assert_eq!(gemini(Some("default")), None);
            assert_eq!(gemini(Some("work")), Some(StartBlock::ExtraAccountUnsupported));
        } else {
            assert_eq!(gemini(None), Some(StartBlock::PlatformUnsupported));
        }
    }

    #[test]
    fn a_local_model_follows_the_harness_it_was_set_up_for() {
        let custom = ResourceSelection::default();
        assert_eq!(start_block(Provider::Local, Some("@agent/qwen3:8b"), None, Some(&custom)), None);
        assert_eq!(start_block(Provider::Local, Some("@agent/@codex/qwen3:8b"), None, Some(&custom)), None);
        // A plain chat model has no harness to carry one.
        assert!(start_block(Provider::Local, Some("qwen3:8b"), None, Some(&custom)).is_some());
        assert_eq!(start_block(Provider::Local, Some("qwen3:8b"), None, None), None);
    }
}
