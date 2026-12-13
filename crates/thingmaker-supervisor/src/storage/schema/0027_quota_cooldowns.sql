CREATE TABLE IF NOT EXISTS quota_cooldowns (
  provider TEXT NOT NULL,
  account_id TEXT NOT NULL,
  pool TEXT NOT NULL CHECK (pool IN ('default', 'gemini', '3p')),
  until_unix_ms INTEGER NOT NULL CHECK (until_unix_ms >= 0),
  reason TEXT NOT NULL,
  source TEXT NOT NULL CHECK (source IN ('reactive', 'preventive')),
  observed_at_unix_ms INTEGER NOT NULL CHECK (observed_at_unix_ms >= 0),
  PRIMARY KEY (provider, account_id, pool)
);
