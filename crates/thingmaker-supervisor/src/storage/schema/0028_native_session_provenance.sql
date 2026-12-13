-- The session provider is immutable. A NULL account means the creator is unknown.
ALTER TABLE sessions ADD COLUMN native_account_id TEXT;
ALTER TABLE sessions ADD COLUMN native_workspace_root TEXT;
-- To roll back to schema 27, restore the migration backup with the app stopped.
