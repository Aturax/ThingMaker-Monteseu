//! Workspace and session metadata records (UX-02, UX-03, F12).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Storage, StorageError, new_id, now_unix_ms};
use crate::{agents::Provider, integrations::member_resources::ResourceSelection};

const RESOURCE_SELECTION: &str = "sessionResourceSelection";
/// Settings key, scoped to a session's row: the account the session was
/// pinned to, when the person chose one for it rather than the provider's
/// active account. A reopened session, and its workers, run on it.
pub const SESSION_ACCOUNT: &str = "sessionAccount";
/// Settings key, scoped to a session's row: this Gemini conversation was
/// started on native `agy acp`, and is reopened on it. One without the mark
/// began on the stream-json bridge and stays there, so a conversation never
/// changes transport between two openings.
pub const GEMINI_NATIVE: &str = "geminiNativeAcp";
/// What a session's row owns in the settings table, deleted with it.
const SESSION_SETTINGS: &str = "'sessionResourceSelection', 'localSessionSetup', 'sessionAccount', 'geminiNativeAcp'";

pub const LOCAL_ENVIRONMENT_ID: &str = "local";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustState {
    Untrusted,
    InspectOnly,
    TrustedLocal,
}

impl TrustState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::InspectOnly => "inspect_only",
            Self::TrustedLocal => "trusted_local",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "inspect_only" => Self::InspectOnly,
            "trusted_local" => Self::TrustedLocal,
            _ => Self::Untrusted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub environment_id: String,
    pub canonical_root: String,
    pub display_path: String,
    /// Stable hash of the canonical root; keys the workspace's worktree
    /// directory (`workspace::identity`).
    pub workspace_hash: String,
    pub trust_state: TrustState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOrigin {
    Desktop,
    Cli,
    Unknown,
    /// A side session: a copy of another session, shown inside it.
    Side,
    /// A fork: a copy of another session, listed under it as a nested
    /// session of its own.
    Fork,
}

impl SessionOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Cli => "cli",
            Self::Unknown => "unknown",
            Self::Side => "side",
            Self::Fork => "fork",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "desktop" => Self::Desktop,
            "cli" => Self::Cli,
            "side" => Self::Side,
            "fork" => Self::Fork,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveState {
    Active,
    Archived,
    /// The agent no longer has the session (its transcript is gone); a
    /// reversible index tombstone, not a deletion.
    Unavailable,
}

impl ArchiveState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
            Self::Unavailable => "unavailable",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "archived" => Self::Archived,
            "unavailable" => Self::Unavailable,
            _ => Self::Active,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: String,
    pub workspace_id: String,
    /// The agent's own id for the session.
    pub agent_session_id: String,
    #[serde(skip)]
    pub native_account_id: Option<String>,
    #[serde(skip)]
    pub native_workspace_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_overlay: Option<String>,
    /// The title the session had, kept after it closes: the provider's own
    /// (Claude Code's ai-title, Codex's thread name) or its first prompt.
    /// `Some("")` means it was looked for and there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_title: Option<String>,
    pub origin: SessionOrigin,
    pub archive_state: ArchiveState,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<i64>,
    /// The provider this session runs on. It decides the launch contract,
    /// where the transcript lives and which account the work is charged to,
    /// so it is a property of the row rather than re-derived on each open.
    pub provider: Provider,
    /// The orchestrator's row, for a worker session a `delegate` opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    pub created_at: i64,
}

impl SessionRecord {
    pub fn native_resume_id(&self, workspace_id: &str, root: &str, provider: Provider, account_id: &str) -> Option<&str> {
        self.can_resume_native(workspace_id, root, provider, account_id).then_some(&self.agent_session_id)
    }

    /// A recorded account or folder must match. An unrecorded one (a session
    /// from before provenance was kept) is unknown, not foreign: its transcript
    /// is still the user's, so it resumes and `session_adopt_native` pins it.
    pub fn can_resume_native(&self, workspace_id: &str, root: &str, provider: Provider, account_id: &str) -> bool {
        self.workspace_id == workspace_id && self.provider == provider
            && self.native_account_id.as_deref().is_none_or(|recorded| recorded == account_id)
            && self.native_workspace_root.as_deref().is_none_or(|recorded| recorded == root)
    }
}

const WORKSPACE_COLUMNS: &str =
    "id, environment_id, canonical_root, display_path, workspace_hash, trust_state, trust_digest, trusted_at, created_at";

fn row_to_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRecord> {
    let trust: String = row.get(5)?;
    Ok(WorkspaceRecord {
        id: row.get(0)?,
        environment_id: row.get(1)?,
        canonical_root: row.get(2)?,
        display_path: row.get(3)?,
        workspace_hash: row.get(4)?,
        trust_state: TrustState::parse(&trust),
        trust_digest: row.get(6)?,
        trusted_at: row.get(7)?,
        created_at: row.get(8)?,
    })
}

const SESSION_COLUMNS: &str =
    "id, workspace_id, agent_session_id, title_overlay, origin, archive_state, pinned, last_seen, created_at, provider, parent_session_id, auto_title, native_account_id, native_workspace_root";

fn row_to_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    let origin: String = row.get(4)?;
    let archive: String = row.get(5)?;
    let pinned: i64 = row.get(6)?;
    Ok(SessionRecord {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        agent_session_id: row.get(2)?,
        title_overlay: row.get(3)?,
        origin: SessionOrigin::parse(&origin),
        archive_state: ArchiveState::parse(&archive),
        pinned: pinned != 0,
        last_seen: row.get(7)?,
        created_at: row.get(8)?,
        // The CHECK constraint admits only known providers.
        provider: Provider::parse(&row.get::<_, String>(9)?).unwrap_or_default(),
        parent_session_id: row.get(10)?,
        auto_title: row.get(11)?,
        native_account_id: row.get(12)?,
        native_workspace_root: row.get(13)?,
    })
}

impl Storage {
    /// Finds or creates the local-environment workspace for a canonical root.
    pub fn workspace_upsert(
        &self,
        canonical_root: &str,
        display_path: &str,
        workspace_hash: &str,
    ) -> Result<WorkspaceRecord, StorageError> {
        if let Some(existing) = self.workspace_by_root(canonical_root)? {
            return Ok(existing);
        }
        let id = new_id();
        let now = now_unix_ms();
        self.conn().execute(
            "INSERT INTO workspaces (id, environment_id, canonical_root, display_path, workspace_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, LOCAL_ENVIRONMENT_ID, canonical_root, display_path, workspace_hash, now],
        )?;
        Ok(WorkspaceRecord {
            id,
            environment_id: LOCAL_ENVIRONMENT_ID.into(),
            canonical_root: canonical_root.into(),
            display_path: display_path.into(),
            workspace_hash: workspace_hash.into(),
            trust_state: TrustState::Untrusted,
            trust_digest: None,
            trusted_at: None,
            created_at: now,
        })
    }

    pub fn workspace_by_root(&self, canonical_root: &str) -> Result<Option<WorkspaceRecord>, StorageError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE environment_id = ?1 AND canonical_root = ?2"),
                params![LOCAL_ENVIRONMENT_ID, canonical_root],
                row_to_workspace,
            )
            .optional()?)
    }

    pub fn workspace_get(&self, id: &str) -> Result<Option<WorkspaceRecord>, StorageError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces WHERE id = ?1"),
                params![id],
                row_to_workspace,
            )
            .optional()?)
    }

    /// Removes a workspace and every desktop record that hangs off it
    /// (sessions, drafts, outbox rows, projection generations, baselines,
    /// artifacts, worktree records). The agents' own transcripts and the files on
    /// disk are untouched: this only forgets the workspace in the desktop.
    pub fn workspace_delete(&self, id: &str) -> Result<(), StorageError> {
        let conn = self.conn();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<(), StorageError> {
            conn.execute("DELETE FROM projection_generations WHERE session_id IN (SELECT id FROM sessions WHERE workspace_id = ?1)", params![id])?;
            conn.execute("DELETE FROM submission_outbox WHERE session_id IN (SELECT id FROM sessions WHERE workspace_id = ?1)", params![id])?;
            conn.execute("DELETE FROM drafts WHERE session_id IN (SELECT id FROM sessions WHERE workspace_id = ?1)", params![id])?;
            conn.execute("DELETE FROM review_baselines WHERE workspace_id = ?1", params![id])?;
            conn.execute("DELETE FROM artifacts WHERE workspace_id = ?1", params![id])?;
            conn.execute("DELETE FROM worktrees WHERE workspace_id = ?1", params![id])?;
            conn.execute("DELETE FROM ultra_reviews WHERE workspace_id = ?1", params![id])?;
            conn.execute(&format!("DELETE FROM settings WHERE key IN ({SESSION_SETTINGS}) AND scope IN (SELECT id FROM sessions WHERE workspace_id = ?1)"), params![id])?;
            conn.execute("DELETE FROM sessions WHERE workspace_id = ?1", params![id])?;
            let removed = conn.execute("DELETE FROM workspaces WHERE id = ?1", params![id])?;
            if removed == 0 {
                return Err(StorageError::NotFound(format!("workspace {id} not found")));
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// Points every desktop record at a workspace folder's new location after
    /// the folder was renamed or moved on disk: the workspace itself, any
    /// workspace nested inside it, and stored paths under it (artifact
    /// sources, worktrees, goal worktrees). Sessions, drafts and the rest hang
    /// off the workspace id and follow it unchanged. `workspace_hash` is kept:
    /// it names the folder the workspace's worktrees already live in.
    pub fn workspace_relocate(
        &self,
        id: &str,
        old_root: &str,
        new_root: &str,
        new_display_path: &str,
    ) -> Result<WorkspaceRecord, StorageError> {
        let old_display: String = self
            .workspace_get(id)?
            .ok_or_else(|| StorageError::NotFound(format!("workspace {id} not found")))?
            .display_path;
        if old_root != new_root && self.workspace_by_root(new_root)?.is_some() {
            return Err(StorageError::Conflict(format!("another workspace already uses {new_root}")));
        }
        let conn = self.conn();
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<(), StorageError> {
            conn.execute(
                "UPDATE workspaces SET canonical_root = ?2, display_path = ?3 WHERE id = ?1",
                params![id, new_root, new_display_path],
            )?;
            // Everything stored under the old folder, whichever separator
            // wrote it, keeps its place relative to the folder.
            for separator in ["/", "\\"] {
                for (table, column) in [
                    ("workspaces", "canonical_root"),
                    ("artifacts", "source_path"),
                    ("worktrees", "path"),
                    ("odysseys", "worktree_path"),
                ] {
                    conn.execute(
                        &format!(
                            "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1)
                             WHERE substr({column}, 1, length(?1) + 1) = ?1 || ?3"
                        ),
                        params![old_root, new_root, separator],
                    )?;
                }
                conn.execute(
                    "UPDATE workspaces SET display_path = ?2 || substr(display_path, length(?1) + 1)
                     WHERE id <> ?4 AND substr(display_path, 1, length(?1) + 1) = ?1 || ?3",
                    params![old_display, new_display_path, separator, id],
                )?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => conn.execute_batch("COMMIT")?,
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(error);
            }
        }
        self.workspace_get(id)?
            .ok_or_else(|| StorageError::NotFound(format!("workspace {id} not found")))
    }

    pub fn workspace_list(&self) -> Result<Vec<WorkspaceRecord>, StorageError> {
        let mut statement = self
            .conn()
            .prepare(&format!("SELECT {WORKSPACE_COLUMNS} FROM workspaces ORDER BY created_at DESC"))?;
        let rows = statement.query_map([], row_to_workspace)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Records a trust decision bound to the reviewed configuration digest.
    pub fn workspace_set_trust(
        &self,
        id: &str,
        state: TrustState,
        trust_digest: Option<&str>,
    ) -> Result<WorkspaceRecord, StorageError> {
        let trusted_at = if state == TrustState::Untrusted { None } else { Some(now_unix_ms()) };
        let changed = self.conn().execute(
            "UPDATE workspaces SET trust_state = ?2, trust_digest = ?3, trusted_at = ?4 WHERE id = ?1",
            params![id, state.as_str(), trust_digest, trusted_at],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("workspace {id} not found")));
        }
        self.workspace_get(id)?
            .ok_or_else(|| StorageError::NotFound(format!("workspace {id} not found")))
    }

    /// Finds or creates the desktop record for a session. An existing row
    /// keeps the provider it was created with: the transcript it already has
    /// was written by that program.
    pub fn session_upsert(
        &self,
        workspace_id: &str,
        agent_session_id: &str,
        origin: SessionOrigin,
        provider: Provider,
    ) -> Result<SessionRecord, StorageError> {
        if let Some(existing) = self.session_by_agent_id(workspace_id, agent_session_id)? {
            if existing.archive_state == ArchiveState::Unavailable {
                self.conn().execute(
                    "UPDATE sessions SET archive_state = 'active', last_seen = ?2 WHERE id = ?1",
                    params![existing.id, now_unix_ms()],
                )?;
                return Ok(SessionRecord {
                    archive_state: ArchiveState::Active,
                    ..existing
                });
            }
            return Ok(existing);
        }
        let id = new_id();
        let now = now_unix_ms();
        self.conn().execute(
            "INSERT INTO sessions (id, workspace_id, agent_session_id, origin, last_seen, created_at, provider)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            params![id, workspace_id, agent_session_id, origin.as_str(), now, provider.as_str()],
        )?;
        Ok(SessionRecord {
            id,
            workspace_id: workspace_id.into(),
            agent_session_id: agent_session_id.into(),
            native_account_id: None,
            native_workspace_root: None,
            title_overlay: None,
            auto_title: None,
            origin,
            archive_state: ArchiveState::Active,
            pinned: false,
            last_seen: Some(now),
            provider,
            parent_session_id: None,
            created_at: now,
        })
    }

    /// Record the exact policy alongside the row. A failed write must not leave a
    /// restricted session discoverable as a session with inherited resources.
    pub fn session_upsert_with_resources(
        &self, workspace_id: &str, agent_id: &str, origin: SessionOrigin, provider: Provider,
        resources: Option<&ResourceSelection>,
    ) -> Result<SessionRecord, StorageError> {
        let transaction = self.conn().unchecked_transaction()?;
        let record = self.session_upsert(workspace_id, agent_id, origin, provider)?;
        // A stored null is an inherited launch policy. A missing key is an older row.
        self.session_set_resources(&record.id, resources)?;
        transaction.commit()?;
        Ok(record)
    }

    /// Record the native creation and its resource policy in one transaction.
    pub fn session_create_native(
        &self, workspace_id: &str, agent_id: &str, origin: SessionOrigin, provider: Provider,
        account_id: &str, resources: Option<&ResourceSelection>,
    ) -> Result<SessionRecord, StorageError> {
        let tx = self.conn().unchecked_transaction()?;
        let row = self.session_create_native_in_transaction(workspace_id, agent_id, origin, provider, account_id, resources)?;
        tx.commit()?;
        Ok(row)
    }

    pub(crate) fn session_create_native_in_transaction(
        &self, workspace_id: &str, agent_id: &str, origin: SessionOrigin, provider: Provider,
        account_id: &str, resources: Option<&ResourceSelection>,
    ) -> Result<SessionRecord, StorageError> {
        let root = self.workspace_get(workspace_id)?.ok_or_else(|| StorageError::NotFound("session workspace missing".into()))?.canonical_root;
        if self.session_by_agent_id(workspace_id, agent_id)?.is_some() {
            return Err(StorageError::Conflict("A fresh attachment returned a previously recorded native session ID".into()));
        }
        let mut row = self.session_upsert(workspace_id, agent_id, origin, provider)?;
        let changed = self.conn().execute(
            "UPDATE sessions SET native_account_id = ?3, native_workspace_root = ?4
             WHERE id = ?1 AND provider = ?2 AND (native_account_id IS NULL OR native_account_id = ?3)
             AND (native_workspace_root IS NULL OR native_workspace_root = ?4)",
            params![row.id, provider.as_str(), account_id, root],
        )?;
        if changed != 1 {
            return Err(StorageError::Conflict("Native session belongs to another account, provider or workspace".into()));
        }
        self.session_set_resources(&row.id, resources)?;
        row.native_account_id = Some(account_id.into());
        row.native_workspace_root = Some(root);
        Ok(row)
    }

    /// Pins a session whose creator was never recorded to the account and
    /// folder it was just resumed on. Recorded values are never overwritten.
    pub fn session_adopt_native(&self, id: &str, provider: Provider, account_id: &str, root: &str) -> Result<bool, StorageError> {
        let changed = self.conn().execute(
            "UPDATE sessions SET native_account_id = COALESCE(native_account_id, ?3),
                                 native_workspace_root = COALESCE(native_workspace_root, ?4)
             WHERE id = ?1 AND provider = ?2 AND (native_account_id IS NULL OR native_workspace_root IS NULL)",
            params![id, provider.as_str(), account_id, root],
        )?;
        Ok(changed == 1)
    }

    fn session_set_resources(&self, id: &str, resources: Option<&ResourceSelection>) -> Result<(), StorageError> {
        self.setting_set(RESOURCE_SELECTION, id, &resources)
    }

    pub fn session_resources(&self, id: &str) -> Result<Option<Option<ResourceSelection>>, StorageError> {
        self.setting_get(RESOURCE_SELECTION, id)
    }

    /// Marks a session as a worker of `parent` (both desktop row ids).
    /// Marks a row as a fork, for a copy that was made without `session/fork`
    /// (a provider that cannot fork starts one with a brief instead).
    pub fn session_mark_fork(&self, id: &str) -> Result<(), StorageError> {
        self.conn().execute("UPDATE sessions SET origin = 'fork' WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn session_set_parent(&self, id: &str, parent: Option<&str>) -> Result<(), StorageError> {
        self.conn().execute("UPDATE sessions SET parent_session_id = ?2 WHERE id = ?1", params![id, parent])?;
        Ok(())
    }

    pub fn session_by_agent_id(
        &self,
        workspace_id: &str,
        agent_session_id: &str,
    ) -> Result<Option<SessionRecord>, StorageError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE workspace_id = ?1 AND agent_session_id = ?2"),
                params![workspace_id, agent_session_id],
                row_to_session,
            )
            .optional()?)
    }

    /// A session row by its own id.
    pub fn session_get(&self, id: &str) -> Result<Option<SessionRecord>, StorageError> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE id = ?1"), params![id], row_to_session)
            .optional()?)
    }

    /// Marks a session the last time the desktop saw it attached.
    pub fn session_touch(&self, id: &str) -> Result<(), StorageError> {
        self.conn()
            .execute("UPDATE sessions SET last_seen = ?2 WHERE id = ?1", params![id, now_unix_ms()])?;
        Ok(())
    }

    pub fn session_list(&self, workspace_id: &str) -> Result<Vec<SessionRecord>, StorageError> {
        let mut statement = self.conn().prepare(&format!(
            "SELECT {SESSION_COLUMNS} FROM sessions WHERE workspace_id = ?1 ORDER BY pinned DESC, last_seen DESC"
        ))?;
        let rows = statement.query_map(params![workspace_id], row_to_session)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Forgets sessions for good: their rows and everything kept about them
    /// (unsent prompts, projection generations, review baselines, drafts,
    /// artifact records). Returns the outbox payload files the prompts were
    /// kept in, for the caller to delete. A Big Thing that ran in one stays,
    /// detached from it.
    pub fn sessions_delete(&self, workspace_id: &str, ids: &[String]) -> Result<Vec<String>, StorageError> {
        let transaction = self.conn().unchecked_transaction()?;
        let mut payloads = Vec::new();
        for id in ids {
            let agent_id: Option<String> = transaction
                .query_row("SELECT agent_session_id FROM sessions WHERE id = ?1 AND workspace_id = ?2", params![id, workspace_id], |row| row.get(0))
                .optional()?;
            let Some(agent_id) = agent_id else { continue };
            {
                let mut statement = transaction.prepare("SELECT payload_ref FROM submission_outbox WHERE session_id = ?1")?;
                payloads.extend(statement.query_map(params![id], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?);
            }
            transaction.execute("DELETE FROM submission_outbox WHERE session_id = ?1", params![id])?;
            transaction.execute("DELETE FROM projection_generations WHERE session_id = ?1", params![id])?;
            transaction.execute("DELETE FROM review_baselines WHERE session_id = ?1", params![id])?;
            transaction.execute("DELETE FROM artifacts WHERE workspace_id = ?1 AND agent_session_id = ?2", params![workspace_id, agent_id])?;
            transaction.execute(&format!("DELETE FROM settings WHERE key IN ({SESSION_SETTINGS}) AND scope = ?1"), params![id])?;
            transaction.execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        }
        transaction.commit()?;
        Ok(payloads)
    }

    pub fn session_set_archive(&self, id: &str, state: ArchiveState) -> Result<(), StorageError> {
        let changed = self.conn().execute(
            "UPDATE sessions SET archive_state = ?2 WHERE id = ?1",
            params![id, state.as_str()],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("session {id} not found")));
        }
        Ok(())
    }

    /// A session's record by the agent's id for it, in whichever workspace.
    pub fn session_by_agent_id_anywhere(&self, agent_session_id: &str) -> Result<Option<SessionRecord>, StorageError> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {SESSION_COLUMNS} FROM sessions WHERE agent_session_id = ?1 LIMIT 1"), params![agent_session_id], row_to_session)
            .optional()?)
    }

    /// Keeps the title a session had, by the agent's id for it (the id every
    /// live attachment and transcript is known by). `""` records that none was
    /// found. Returns whether anything changed.
    pub fn session_set_auto_title(&self, agent_session_id: &str, title: &str) -> Result<bool, StorageError> {
        let changed = self.conn().execute(
            "UPDATE sessions SET auto_title = ?2 WHERE agent_session_id = ?1 AND auto_title IS NOT ?2",
            params![agent_session_id, title.trim()],
        )?;
        Ok(changed > 0)
    }

    /// Sets or clears the desktop's display name for a session. An overlay
    /// only: the agent's own transcript and session store are never written
    /// (ADR-006), so a rename here cannot desynchronise them.
    pub fn session_set_title_overlay(&self, id: &str, title: Option<&str>) -> Result<(), StorageError> {
        let trimmed = title.map(str::trim).filter(|value| !value.is_empty());
        let changed = self
            .conn()
            .execute("UPDATE sessions SET title_overlay = ?2 WHERE id = ?1", params![id, trimmed])?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("session {id} not found")));
        }
        Ok(())
    }

    /// Pins or unpins a session. Like the archive flag this is an index
    /// decision only: the agent's transcript is never touched (ADR-006). Pinned
    /// sessions already sort first in [`Self::session_list`].
    pub fn session_set_pinned(&self, id: &str, pinned: bool) -> Result<(), StorageError> {
        let changed = self
            .conn()
            .execute("UPDATE sessions SET pinned = ?2 WHERE id = ?1", params![id, pinned as i64])?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("session {id} not found")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_sessions_take_their_unsent_prompts_and_nothing_else() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "~/p", "w-1").unwrap();
        let gone = storage.session_upsert(&workspace.id, "agent-gone", SessionOrigin::Desktop, Provider::Claude).unwrap();
        let kept = storage.session_upsert(&workspace.id, "agent-kept", SessionOrigin::Desktop, Provider::Codex).unwrap();
        storage.outbox_insert("r1", &gone.id, "h", "outbox/r1.json", crate::ids::DecimalId(1)).unwrap();
        storage.outbox_insert("r2", &kept.id, "h", "outbox/r2.json", crate::ids::DecimalId(1)).unwrap();
        for row in [&gone, &kept] {
            storage.setting_set(SESSION_ACCOUNT, &row.id, &"work").unwrap();
            storage.setting_set(GEMINI_NATIVE, &row.id, &true).unwrap();
        }

        let payloads = storage.sessions_delete(&workspace.id, std::slice::from_ref(&gone.id)).unwrap();

        assert_eq!(payloads, vec!["outbox/r1.json".to_string()]);
        assert!(storage.session_get(&gone.id).unwrap().is_none());
        // What the row owned in the settings goes with it, and only that.
        assert!(storage.setting_get::<String>(SESSION_ACCOUNT, &gone.id).unwrap().is_none());
        assert!(storage.setting_get::<bool>(GEMINI_NATIVE, &gone.id).unwrap().is_none());
        assert_eq!(storage.setting_get::<String>(SESSION_ACCOUNT, &kept.id).unwrap().as_deref(), Some("work"));
        assert_eq!(storage.setting_get::<bool>(GEMINI_NATIVE, &kept.id).unwrap(), Some(true));
        assert!(storage.outbox_get("r1").unwrap().is_none());
        assert!(storage.session_get(&kept.id).unwrap().is_some());
        assert!(storage.outbox_get("r2").unwrap().is_some());
        // A session of another workspace is not reachable through this one.
        let other = storage.workspace_upsert("/q", "~/q", "w-2").unwrap();
        let theirs = storage.session_upsert(&other.id, "agent-theirs", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.sessions_delete(&workspace.id, std::slice::from_ref(&theirs.id)).unwrap();
        assert!(storage.session_get(&theirs.id).unwrap().is_some());
    }

    #[test]
    fn workspaces_are_unique_by_root_and_record_trust() {
        let storage = Storage::open_in_memory().unwrap();
        let first = storage.workspace_upsert("/p", "~/p", "w-1").unwrap();
        let again = storage.workspace_upsert("/p", "~/p", "w-1").unwrap();
        assert_eq!(first.id, again.id);
        assert_eq!(first.trust_state, TrustState::Untrusted);
        let trusted = storage
            .workspace_set_trust(&first.id, TrustState::TrustedLocal, Some("cfg-digest"))
            .unwrap();
        assert_eq!(trusted.trust_state, TrustState::TrustedLocal);
        assert!(trusted.trusted_at.is_some());
        assert_eq!(storage.workspace_list().unwrap().len(), 1);
        assert!(matches!(
            storage.workspace_set_trust("nope", TrustState::InspectOnly, None),
            Err(StorageError::NotFound(_))
        ));
    }

    #[test]
    fn a_fork_is_kept_as_one_nested_under_its_source_until_moved_out() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        let main = storage.session_upsert(&workspace.id, "main", SessionOrigin::Desktop, Provider::Claude).unwrap();
        let copy = storage.session_upsert(&workspace.id, "copy", SessionOrigin::Fork, Provider::Claude).unwrap();
        storage.session_set_parent(&copy.id, Some(&main.id)).unwrap();
        let read = storage.session_by_agent_id(&workspace.id, "copy").unwrap().unwrap();
        assert_eq!((read.origin, read.parent_session_id.as_deref()), (SessionOrigin::Fork, Some(main.id.as_str())));

        // A copy made by brief starts as an ordinary session and is marked.
        let briefed = storage.session_upsert(&workspace.id, "briefed", SessionOrigin::Desktop, Provider::Gemini).unwrap();
        storage.session_mark_fork(&briefed.id).unwrap();
        assert_eq!(storage.session_by_agent_id(&workspace.id, "briefed").unwrap().unwrap().origin, SessionOrigin::Fork);

        storage.session_set_parent(&copy.id, None).unwrap();
        let moved = storage.session_by_agent_id(&workspace.id, "copy").unwrap().unwrap();
        assert_eq!((moved.origin, moved.parent_session_id), (SessionOrigin::Fork, None), "moved out, still a fork");
    }

    #[test]
    fn pinning_sorts_a_session_first_without_touching_its_transcript_flags() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        let older = storage.session_upsert(&workspace.id, "old", SessionOrigin::Desktop, Provider::Claude).unwrap();
        let newer = storage.session_upsert(&workspace.id, "new", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.session_touch(&newer.id).unwrap();
        assert!(storage.session_list(&workspace.id).unwrap().iter().all(|session| !session.pinned));

        storage.session_set_pinned(&older.id, true).unwrap();

        let listed = storage.session_list(&workspace.id).unwrap();
        assert_eq!(listed[0].agent_session_id, "old", "pinned sessions sort first");
        assert!(listed[0].pinned);
        assert_eq!(listed[0].archive_state, ArchiveState::Active, "pinning is not archiving");
        assert_eq!(listed.iter().filter(|session| session.pinned).count(), 1);

        storage.session_set_pinned(&older.id, false).unwrap();
        assert!(storage.session_list(&workspace.id).unwrap().iter().all(|session| !session.pinned));
        assert!(matches!(storage.session_set_pinned("nope", true), Err(StorageError::NotFound(_))));
    }

    #[test]
    fn a_session_keeps_its_title_beside_any_rename() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        let session = storage.session_upsert(&workspace.id, "s-1", SessionOrigin::Desktop, Provider::Claude).unwrap();
        assert_eq!(session.auto_title, None, "not looked for yet");

        assert!(storage.session_set_auto_title("s-1", "Fix the loading screen").unwrap());
        assert!(!storage.session_set_auto_title("s-1", "Fix the loading screen").unwrap(), "the same title again is no change");
        assert!(storage.session_set_auto_title("s-1", "Game loading screen with chibi animation").unwrap(), "the provider's own title replaces the prompt's");
        let kept = storage.session_by_agent_id_anywhere("s-1").unwrap().unwrap();
        assert_eq!(kept.auto_title.as_deref(), Some("Game loading screen with chibi animation"));
        assert_eq!(kept.id, session.id);

        // A rename is separate and wins; clearing it gives the kept title back.
        storage.session_set_title_overlay(&session.id, Some("Loading screen")).unwrap();
        let renamed = storage.session_by_agent_id(&workspace.id, "s-1").unwrap().unwrap();
        assert_eq!((renamed.title_overlay.as_deref(), renamed.auto_title.as_deref()), (Some("Loading screen"), Some("Game loading screen with chibi animation")));

        // "Looked for, none found" is remembered, and is not "not looked for".
        let other = storage.session_upsert(&workspace.id, "s-2", SessionOrigin::Desktop, Provider::Claude).unwrap();
        assert!(storage.session_set_auto_title(&other.agent_session_id, "").unwrap());
        assert_eq!(storage.session_by_agent_id_anywhere("s-2").unwrap().unwrap().auto_title.as_deref(), Some(""));
        assert!(!storage.session_set_auto_title("nobody", "x").unwrap(), "no such session changes nothing");
        assert_eq!(storage.session_by_agent_id_anywhere("nobody").unwrap(), None);
    }

    #[test]
    fn renaming_stores_a_display_overlay_and_blank_clears_it() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        let session = storage.session_upsert(&workspace.id, "s-1", SessionOrigin::Desktop, Provider::Claude).unwrap();
        assert_eq!(session.title_overlay, None);

        storage.session_set_title_overlay(&session.id, Some("  Season 2 planning  ")).unwrap();
        let renamed = storage.session_by_agent_id(&workspace.id, "s-1").unwrap().unwrap();
        assert_eq!(renamed.title_overlay.as_deref(), Some("Season 2 planning"), "surrounding space is not part of a name");
        assert_eq!(renamed.agent_session_id, "s-1", "the rename is an overlay, not a new identity");

        // Blank means "no overlay", so the derived title comes back.
        storage.session_set_title_overlay(&session.id, Some("   ")).unwrap();
        assert_eq!(storage.session_by_agent_id(&workspace.id, "s-1").unwrap().unwrap().title_overlay, None);
        storage.session_set_title_overlay(&session.id, Some("Named")).unwrap();
        storage.session_set_title_overlay(&session.id, None).unwrap();
        assert_eq!(storage.session_by_agent_id(&workspace.id, "s-1").unwrap().unwrap().title_overlay, None);
        assert!(matches!(storage.session_set_title_overlay("nope", Some("x")), Err(StorageError::NotFound(_))));
    }

    #[test]
    fn a_session_keeps_the_provider_it_was_created_with_and_revives_from_a_tombstone() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        let created = storage
            .session_upsert(&workspace.id, "d847b2a3-c7b5-4459-8b0f-02fdd03031a4", SessionOrigin::Desktop, Provider::Claude)
            .unwrap();
        assert_eq!(created.provider, Provider::Claude);
        storage.session_set_archive(&created.id, ArchiveState::Unavailable).unwrap();
        let revived = storage
            .session_upsert(&workspace.id, "d847b2a3-c7b5-4459-8b0f-02fdd03031a4", SessionOrigin::Desktop, Provider::Claude)
            .unwrap();
        assert_eq!(revived.id, created.id, "record survives absence");
        assert_eq!(revived.archive_state, ArchiveState::Active);
    }

    #[test]
    fn a_session_can_be_stored_for_every_provider() {
        let storage = Storage::open_in_memory().unwrap();
        let workspace = storage.workspace_upsert("/p", "/p", "w-1").unwrap();
        for provider in Provider::ALL {
            let stored = storage.session_upsert(&workspace.id, provider.as_str(), SessionOrigin::Desktop, provider).unwrap_or_else(|error| panic!("{provider:?}: {error}"));
            assert_eq!(stored.provider, provider);
        }
    }

    #[test]
    fn relocating_moves_the_workspace_and_what_lies_under_it_only() {
        let storage = Storage::open_in_memory().unwrap();
        let moved = storage.workspace_upsert("/r/game", "~/r/game", "w-game").unwrap();
        let nested = storage.workspace_upsert("/r/game/tools", "~/r/game/tools", "w-tools").unwrap();
        let sibling = storage.workspace_upsert("/r/game-old", "~/r/game-old", "w-sib").unwrap();
        let session = storage.session_upsert(&moved.id, "s-1", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.worktree_insert(&moved.id, "/r/game/.wt/a", "b", "main").unwrap();
        storage.worktree_insert(&sibling.id, "/r/game-old/.wt/a", "b", "main").unwrap();

        let record = storage.workspace_relocate(&moved.id, "/r/game", "/r/kidgame", "~/r/kidgame").unwrap();

        assert_eq!(record.canonical_root, "/r/kidgame");
        assert_eq!(record.display_path, "~/r/kidgame");
        assert_eq!(record.workspace_hash, "w-game", "the worktrees' folder name is kept");
        let nested = storage.workspace_get(&nested.id).unwrap().unwrap();
        assert_eq!((nested.canonical_root.as_str(), nested.display_path.as_str()), ("/r/kidgame/tools", "~/r/kidgame/tools"));
        assert_eq!(storage.workspace_get(&sibling.id).unwrap().unwrap().canonical_root, "/r/game-old", "a name that only starts the same is not under it");
        assert!(storage.worktree_by_path("/r/kidgame/.wt/a").unwrap().is_some());
        assert!(storage.worktree_by_path("/r/game-old/.wt/a").unwrap().is_some());
        assert_eq!(storage.session_get(&session.id).unwrap().unwrap().workspace_id, moved.id);
        assert!(matches!(
            storage.workspace_relocate(&moved.id, "/r/kidgame", "/r/game-old", "~/r/game-old"),
            Err(StorageError::Conflict(_))
        ));
    }

    #[test]
    fn workspace_delete_removes_dependent_records_but_not_others() {
        let storage = Storage::open_in_memory().unwrap();
        let keep = storage.workspace_upsert("/tmp/keep", "/tmp/keep", "w-keep").unwrap();
        let gone = storage.workspace_upsert("/tmp/gone", "/tmp/gone", "w-gone").unwrap();
        let session = storage.session_upsert(&gone.id, "s-1", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.outbox_insert("req-1", &session.id, "h", "outbox/req-1.json", crate::ids::DecimalId(1)).unwrap();
        storage.session_upsert(&keep.id, "s-2", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.workspace_delete(&gone.id).unwrap();
        assert!(storage.workspace_get(&gone.id).unwrap().is_none());
        assert!(storage.session_list(&gone.id).unwrap().is_empty());
        assert!(storage.outbox_get("req-1").unwrap().is_none());
        assert_eq!(storage.session_list(&keep.id).unwrap().len(), 1);
        assert!(matches!(storage.workspace_delete("missing").unwrap_err(), StorageError::NotFound(_)));
    }
}
