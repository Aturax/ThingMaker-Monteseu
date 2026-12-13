use rusqlite::params;

use super::{Storage, StorageError};
use crate::{
    agents::Provider,
    delegation::combo::{Cooldown, CooldownKey, CooldownPool, CooldownScope, CooldownSource},
};

impl Storage {
    /// Loads active rows and prunes expired ones in the same transaction.
    pub fn quota_cooldowns_load(
        &self,
        now: u64,
    ) -> Result<Vec<(CooldownKey, Cooldown)>, StorageError> {
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "DELETE FROM quota_cooldowns WHERE until_unix_ms <= ?1",
            [i64::try_from(now).unwrap_or(i64::MAX)],
        )?;
        let mut stmt = tx.prepare(
            "SELECT provider, account_id, pool, until_unix_ms, reason, source, observed_at_unix_ms FROM quota_cooldowns",
        )?;
        let mut rows = stmt.query([])?;
        let mut active = Vec::new();
        while let Some(row) = rows.next()? {
            let provider: String = row.get(0)?;
            let provider = Provider::ALL
                .into_iter()
                .find(|value| value.as_str() == provider)
                .ok_or_else(|| {
                    StorageError::Integrity(format!("unknown cooldown provider {provider:?}"))
                })?;
            let pool: String = row.get(2)?;
            let pool = CooldownPool::ALL
                .into_iter()
                .find(|value| value.as_str() == pool)
                .ok_or_else(|| {
                    StorageError::Integrity(format!("unknown cooldown pool {pool:?}"))
                })?;
            let source = match row.get::<_, String>(5)?.as_str() {
                "reactive" => CooldownSource::Reactive,
                "preventive" => CooldownSource::Preventive,
                value => {
                    return Err(StorageError::Integrity(format!(
                        "unknown cooldown source {value:?}"
                    )));
                }
            };
            active.push((
                CooldownKey {
                    provider,
                    account_id: row.get(1)?,
                    pool,
                },
                Cooldown {
                    until_unix_ms: row.get::<_, i64>(3)? as u64,
                    reason: row.get(4)?,
                    source,
                    observed_at_unix_ms: row.get::<_, i64>(6)? as u64,
                },
            ));
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        Ok(active)
    }

    /// Writes a cooldown accepted by the live book under its lock.
    pub fn quota_cooldown_upsert(
        &self,
        key: &CooldownKey,
        cooldown: &Cooldown,
    ) -> Result<(), StorageError> {
        let timestamp = |value| {
            i64::try_from(value).map_err(|_| {
                StorageError::Invalid("cooldown timestamp exceeds SQLite integer range".into())
            })
        };
        self.conn().execute(
            "INSERT INTO quota_cooldowns (provider, account_id, pool, until_unix_ms, reason, source, observed_at_unix_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (provider, account_id, pool) DO UPDATE SET until_unix_ms = excluded.until_unix_ms,
               reason = excluded.reason, source = excluded.source, observed_at_unix_ms = excluded.observed_at_unix_ms",
            params![key.provider.as_str(), key.account_id, key.pool.as_str(), timestamp(cooldown.until_unix_ms)?,
                cooldown.reason, cooldown.source.as_str(), timestamp(cooldown.observed_at_unix_ms)?],
        )?;
        Ok(())
    }

    /// Removes every row matching the supplied fields, or all rows for an empty scope.
    pub fn quota_cooldowns_delete(&self, scope: &CooldownScope) -> Result<(), StorageError> {
        self.conn().execute(
            "DELETE FROM quota_cooldowns
             WHERE (?1 IS NULL OR provider = ?1) AND (?2 IS NULL OR account_id = ?2) AND (?3 IS NULL OR pool = ?3)",
            params![scope.provider.map(Provider::as_str), scope.account_id, scope.pool.map(CooldownPool::as_str)],
        )?;
        Ok(())
    }
}
