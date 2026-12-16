use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use fs4::{FileExt, TryLockError};
use serde::{Deserialize, Serialize};

use crate::auth;
use crate::usage::{ResetCredit, UsageInfo};

static CACHE_LOCK: Mutex<()> = Mutex::new(());
const CACHE_LOCK_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
const CACHE_LOCK_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    ts: u64,
    primary_used: Option<f64>,
    #[serde(default)]
    primary_disabled: bool,
    primary_reset: Option<i64>,
    #[serde(default)]
    primary_window_minutes: Option<i64>,
    secondary_used: Option<f64>,
    #[serde(default)]
    secondary_disabled: bool,
    secondary_reset: Option<i64>,
    #[serde(default)]
    secondary_window_minutes: Option<i64>,
    #[serde(default)]
    credits_balance: Option<f64>,
    #[serde(default)]
    unlimited_credits: Option<bool>,
    #[serde(default)]
    plan_type: Option<String>,
    #[serde(default)]
    reset_credits_available_count: Option<u64>,
    #[serde(default)]
    reset_credits: Vec<ResetCredit>,
    #[serde(default)]
    reset_credits_error: Option<String>,
    #[serde(default)]
    account_limited: bool,
    #[serde(default)]
    rate_limit_reached_type: Option<String>,
    #[serde(default)]
    individual_limit: Option<Box<crate::usage::SpendControlLimit>>,
    #[serde(default)]
    additional_limits: Vec<crate::usage::AdditionalRateLimit>,
    /// When the usage endpoint last answered for this alias. The status line
    /// refreshes `ts` without it, so this tells when the rest of the reading
    /// (per-model windows) needs the endpoint again.
    /// Absent in caches written before it existed: then `ts` stands in.
    #[serde(default)]
    api_ts: Option<u64>,
}

#[derive(Serialize, Deserialize, Default)]
struct CacheFile {
    entries: HashMap<String, CacheEntry>,
    /// Tracks the last time each profile was selected by `use` (unix seconds).
    #[serde(default)]
    last_used: HashMap<String, i64>,
    /// Per-key rate-limit cooldown expiry timestamps (unix seconds).
    #[serde(default)]
    cooldowns: HashMap<String, u64>,
}

fn cache_path() -> Result<PathBuf> {
    Ok(auth::app_home()?.join("cache.json"))
}

fn cache_lock_path() -> Result<PathBuf> {
    Ok(auth::app_home()?.join("cache.lock"))
}

fn open_cache_lock_file(path: &std::path::Path) -> Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating cache directory {}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                .with_context(|| format!("setting permissions on {}", parent.display()))?;
        }
    }
    std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("opening cache lock {}", path.display()))
}

fn with_cache_file_lock_at<T>(
    path: &std::path::Path,
    timeout: Duration,
    operation: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let file = open_cache_lock_file(path)?;
    let deadline = Instant::now() + timeout;
    loop {
        match FileExt::try_lock(&file) {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(CACHE_LOCK_POLL_INTERVAL);
            }
            Err(TryLockError::WouldBlock) => {
                anyhow::bail!(
                    "cache lock {} remained held for {:.3}s; refusing to replace the live lock file",
                    path.display(),
                    timeout.as_secs_f64()
                );
            }
            Err(TryLockError::Error(err)) => {
                return Err(anyhow::Error::from(err))
                    .with_context(|| format!("locking cache file {}", path.display()));
            }
        }
    }
    operation()
}

fn with_cache_lock<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    let _process_lock = CACHE_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("cache process lock poisoned"))?;
    with_cache_file_lock_at(&cache_lock_path()?, CACHE_LOCK_WAIT_TIMEOUT, operation)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn ttl() -> u64 {
    crate::config::get().cache.ttl
}

fn load_cache() -> CacheFile {
    let path = match cache_path() {
        Ok(p) => p,
        Err(_) => return CacheFile::default(),
    };
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_cache(cache: &CacheFile) -> Result<()> {
    let path = cache_path()?;
    let json = serde_json::to_string(cache).context("serializing cache")?;
    auth::atomic_write_private(&path, json.as_bytes())
        .with_context(|| format!("writing cache file {}", path.display()))
}

fn to_entry(u: &UsageInfo) -> CacheEntry {
    CacheEntry {
        ts: u
            .fetched_at
            .and_then(|value| u64::try_from(value).ok())
            .unwrap_or_else(now_secs),
        primary_used: u.primary.as_ref().and_then(|w| w.used_percent),
        primary_disabled: u.primary.as_ref().is_some_and(|w| w.disabled),
        primary_reset: u.primary.as_ref().and_then(|w| w.resets_at),
        primary_window_minutes: u.primary.as_ref().and_then(|w| w.window_minutes),
        secondary_used: u.secondary.as_ref().and_then(|w| w.used_percent),
        secondary_disabled: u.secondary.as_ref().is_some_and(|w| w.disabled),
        secondary_reset: u.secondary.as_ref().and_then(|w| w.resets_at),
        secondary_window_minutes: u.secondary.as_ref().and_then(|w| w.window_minutes),
        credits_balance: u.credits_balance,
        unlimited_credits: u.unlimited_credits,
        plan_type: u.plan_type.clone(),
        reset_credits_available_count: u.reset_credits_available_count,
        reset_credits: u.reset_credits.clone(),
        reset_credits_error: u.reset_credits_error.clone(),
        account_limited: u.account_limited,
        rate_limit_reached_type: u.rate_limit_reached_type.clone(),
        individual_limit: u.individual_limit.clone(),
        additional_limits: u.additional_limits.clone(),



        api_ts: None,
    }
}

fn from_entry(e: &CacheEntry) -> UsageInfo {
    use crate::usage::WindowUsage;
    let primary = if e.primary_used.is_some() || e.primary_reset.is_some() || e.primary_disabled {
        Some(WindowUsage {
            used_percent: e.primary_used,
            resets_at: e.primary_reset,
            window_minutes: e.primary_window_minutes,
            disabled: e.primary_disabled,
        })
    } else {
        None
    };
    let secondary = if e.secondary_used.is_some() || e.secondary_reset.is_some() || e.secondary_disabled {
        Some(WindowUsage {
            used_percent: e.secondary_used,
            resets_at: e.secondary_reset,
            window_minutes: e.secondary_window_minutes,
            disabled: e.secondary_disabled,
        })
    } else {
        None
    };
    UsageInfo {
        fetched_at: Some(e.ts as i64),
        primary,
        secondary,
        credits_balance: e.credits_balance,
        unlimited_credits: e.unlimited_credits,
        plan_type: e.plan_type.clone(),
        reset_credits_available_count: e.reset_credits_available_count,
        reset_credits: e.reset_credits.clone(),
        reset_credits_error: e.reset_credits_error.clone(),
        account_limited: e.account_limited,
        rate_limit_reached_type: e.rate_limit_reached_type.clone(),
        individual_limit: e.individual_limit.clone(),
        additional_limits: e.additional_limits.clone(),
        subscription_status: None,



    }
}

/// Get cached usage for an alias if within TTL.
pub fn get(alias: &str) -> Option<UsageInfo> {
    match with_cache_lock(|| {
        let cache = load_cache();
        let Some(entry) = cache.entries.get(alias) else {
            return Ok(None);
        };
        let now = now_secs();
        if now.saturating_sub(entry.ts) > ttl()
            || now.saturating_sub(entry.api_ts.unwrap_or(entry.ts)) > ttl().max(ENDPOINT_REFRESH_SECS)
        {
            return Ok(None);
        }
        Ok(cache.entries.get(alias).map(from_entry))
    }) {
        Ok(value) => value,
        Err(err) => {
            tracing::warn!("Failed to read cache for {alias}: {err}");
            None
        }
    }
}

/// Get cached usage for an alias, ignoring the TTL.
pub fn get_stale(alias: &str) -> Option<UsageInfo> {
    match with_cache_lock(|| Ok(load_cache().entries.get(alias).map(from_entry))) {
        Ok(value) => value,
        Err(err) => {
            tracing::warn!("Failed to read stale cache for {alias}: {err}");
            None
        }
    }
}

/// Record a rate-limit cooldown for `key` until `until_unix_secs` (unix seconds).
pub fn set_cooldown(key: &str, until_unix_secs: u64) {
    if let Err(err) = with_cache_lock(|| {
        let mut cache = load_cache();
        cache.cooldowns.insert(key.to_string(), until_unix_secs);
        save_cache(&cache)
    }) {
        tracing::warn!("Failed to write cooldown for {key}: {err}");
    }
}

/// Return the cooldown expiry (unix seconds) for `key` while it is still in the future.
pub fn cooldown_until(key: &str) -> Option<u64> {
    match with_cache_lock(|| {
        let cache = load_cache();
        let now = now_secs();
        Ok(cache.cooldowns.get(key).copied().filter(|&until| until > now))
    }) {
        Ok(value) => value,
        Err(err) => {
            tracing::warn!("Failed to read cooldown for {key}: {err}");
            None
        }
    }
}

/// Store usage result in cache.
pub fn put(alias: &str, usage: &UsageInfo) {
    if let Err(err) = with_cache_lock(|| {
        let mut cache = load_cache();
        let mut entry = to_entry(usage);
        entry.api_ts = Some(entry.ts);
        cache.entries.insert(alias.to_string(), entry);
        cache.cooldowns.remove(alias);
        save_cache(&cache)
    }) {
        tracing::warn!("Failed to write cache: {err}");
    }
}

/// How often an alias fed by the status line still asks the usage endpoint.
const ENDPOINT_REFRESH_SECS: u64 = 15 * 60;
/// Move every record keyed by `old` over to `new`. Returns whether anything moved.
fn migrate_alias(cache: &mut CacheFile, old: &str, new: &str) -> bool {
    // A profile can have been used but never fetched, so each map is checked.
    let mut changed = false;
    if let Some(entry) = cache.entries.remove(old) {
        cache.entries.insert(new.to_string(), entry);
        changed = true;
    }
    if let Some(ts) = cache.last_used.remove(old) {
        cache.last_used.insert(new.to_string(), ts);
        changed = true;
    }
    changed
}

/// Get the last-used timestamp for an alias (0 if never used).
pub fn get_last_used(alias: &str) -> i64 {
    match with_cache_lock(|| Ok(load_cache().last_used.get(alias).copied().unwrap_or(0))) {
        Ok(value) => value,
        Err(err) => {
            tracing::warn!("Failed to read last-used cache for {alias}: {err}");
            0
        }
    }
}

/// Record that an alias was just selected by `use`.
pub fn set_last_used(alias: &str) -> Result<()> {
    with_cache_lock(|| {
        let mut cache = load_cache();
        cache
            .last_used
            .insert(alias.to_string(), crate::auth::now_unix_secs());
        save_cache(&cache).context("writing last_used cache")
    })
}

pub fn rename(old: &str, new: &str) -> Result<()> {
    with_cache_lock(|| {
        let mut cache = load_cache();
        if migrate_alias(&mut cache, old, new) {
            save_cache(&cache)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs4::FileExt;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn test_cache_entry_deserialize_without_optional_fields() {
        let entry: CacheEntry = serde_json::from_value(json!({
            "ts": 123,
            "primary_used": 25.0,
            "primary_reset": 456,
            "secondary_used": null,
            "secondary_reset": null
        }))
        .unwrap();
        let usage = from_entry(&entry);
        assert!(!usage.primary.as_ref().unwrap().disabled);
        assert!(!entry.secondary_disabled);
        assert_eq!(usage.primary.unwrap().used_percent, Some(25.0));
        assert!(usage.secondary.is_none());
        assert!(!usage.account_limited);
    }

    fn disabled_usage() -> UsageInfo {
        let window = crate::usage::WindowUsage {
            used_percent: Some(53.1232),
            disabled: true,
            resets_at: Some(crate::auth::now_unix_secs() + 3600),
            window_minutes: Some(300),
        };
        UsageInfo {
            primary: Some(window.clone()),
            secondary: Some(window.clone()),
            additional_limits: vec![crate::usage::AdditionalRateLimit {
                limit_name: Some("Gemini".into()),
                primary: Some(window.clone()),
                secondary: Some(window),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn assert_disabled_windows(usage: &UsageInfo) {
        let gemini = &usage.additional_limits[0];
        for window in [&usage.primary, &usage.secondary, &gemini.primary, &gemini.secondary] {
            let window = window.as_ref().expect("cached window");
            assert!(window.disabled);
            assert_eq!(window.used_percent, Some(53.1232));
        }
    }

    #[test]
    fn disabled_windows_survive_cache_serialization() {
        let encoded = serde_json::to_vec(&to_entry(&disabled_usage())).unwrap();
        let entry: CacheEntry = serde_json::from_slice(&encoded).unwrap();
        assert_disabled_windows(&from_entry(&entry));
        let flag_only = UsageInfo {
            primary: Some(crate::usage::WindowUsage { disabled: true, ..Default::default() }),
            secondary: Some(crate::usage::WindowUsage { disabled: true, ..Default::default() }),
            ..Default::default()
        };
        let restored = from_entry(&to_entry(&flag_only));
        assert!(restored.primary.unwrap().disabled);
        assert!(restored.secondary.unwrap().disabled);
    }

    #[test]
    fn disabled_windows_survive_cache_put_get() {
        let _lock = crate::profile::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir_in(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target")).unwrap();
        struct RestoreHome(Option<std::ffi::OsString>);
        impl Drop for RestoreHome {
            fn drop(&mut self) {
                unsafe {
                    match &self.0 {
                        Some(value) => std::env::set_var("PAPER_AGY_SWITCH_HOME", value),
                        None => std::env::remove_var("PAPER_AGY_SWITCH_HOME"),
                    }
                }
            }
        }
        let _restore = RestoreHome(std::env::var_os("PAPER_AGY_SWITCH_HOME"));
        unsafe { std::env::set_var("PAPER_AGY_SWITCH_HOME", dir.path()); }
        put("disabled", &disabled_usage());
        assert_disabled_windows(&get("disabled").expect("usage persisted by put"));
    }

    #[test]
    fn migrate_alias_moves_usage_and_last_used() {
        let mut cache = CacheFile::default();
        cache.last_used.insert("old".into(), 7);
        cache.entries.insert(
            "old".into(),
            to_entry(&UsageInfo {
                fetched_at: Some(5),
                ..Default::default()
            }),
        );

        assert!(migrate_alias(&mut cache, "old", "new"));
        assert!(!cache.entries.contains_key("old"));
        assert!(cache.entries.contains_key("new"));
        assert_eq!(cache.last_used.get("new"), Some(&7));
        assert!(!migrate_alias(&mut cache, "missing", "other"));
    }

    #[test]
    fn cache_mutation_waits_for_cross_process_lock() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("cache.lock");
        let holder = open_cache_lock_file(&lock_path).unwrap();
        FileExt::lock(&holder).unwrap();

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker_path = lock_path.clone();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            done_tx
                .send(with_cache_file_lock_at(
                    &worker_path,
                    Duration::from_secs(1),
                    || Ok(()),
                ))
                .unwrap();
        });
        started_rx.recv().unwrap();
        assert!(
            done_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "cache mutation must wait for an independently-held OS lock"
        );

        drop(holder);
        done_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn cache_lock_timeout_preserves_live_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("cache.lock");
        let holder = open_cache_lock_file(&lock_path).unwrap();
        std::fs::write(&lock_path, "holder-marker").unwrap();
        FileExt::lock(&holder).unwrap();

        let err =
            with_cache_file_lock_at(&lock_path, Duration::from_millis(25), || Ok(())).unwrap_err();
        assert!(err.to_string().contains("cache lock"));
        let reopened = open_cache_lock_file(&lock_path).unwrap();
        assert!(matches!(
            FileExt::try_lock(&reopened),
            Err(fs4::TryLockError::WouldBlock)
        ));
        FileExt::unlock(&holder).unwrap();
        assert_eq!(
            std::fs::read_to_string(&lock_path).unwrap(),
            "holder-marker"
        );
    }

    #[test]
    fn cache_round_trip_keeps_per_model_weekly_windows() {
        let usage = UsageInfo {
            fetched_at: Some(10),
            additional_limits: vec![crate::usage::AdditionalRateLimit {
                limit_name: Some("Fable".to_string()),
                secondary: Some(crate::usage::WindowUsage {
                    used_percent: Some(100.0),
                    resets_at: Some(999),
                    window_minutes: Some(10080),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };

        let restored = from_entry(&to_entry(&usage));
        assert_eq!(restored.additional_limits.len(), 1);
        let model = &restored.additional_limits[0];
        assert_eq!(model.limit_name.as_deref(), Some("Fable"));
        let window = model.secondary.as_ref().expect("weekly window kept");
        assert_eq!(window.used_percent, Some(100.0));
        assert_eq!(window.resets_at, Some(999));
    }

    struct IsolatedHome {
        _dir: tempfile::TempDir,
        previous: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl IsolatedHome {
        fn new() -> Self {
            let lock = crate::profile::TEST_ENV_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let dir = tempfile::tempdir_in(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
            )
            .unwrap();
            let previous = std::env::var_os("PAPER_AGY_SWITCH_HOME");
            unsafe {
                std::env::set_var("PAPER_AGY_SWITCH_HOME", dir.path());
            }
            Self {
                _dir: dir,
                previous,
                _lock: lock,
            }
        }
    }

    impl Drop for IsolatedHome {
        fn drop(&mut self) {
            unsafe {
                match &self.previous {
                    Some(value) => std::env::set_var("PAPER_AGY_SWITCH_HOME", value),
                    None => std::env::remove_var("PAPER_AGY_SWITCH_HOME"),
                }
            }
        }
    }

    #[test]
    fn cooldown_set_get_expire_and_put_clears() {
        let _home = IsolatedHome::new();

        // A cache JSON written before `cooldowns` existed must still deserialize.
        let legacy: CacheFile = serde_json::from_value(json!({
            "entries": {},
            "last_used": { "a": 42 }
        }))
        .unwrap();
        assert_eq!(legacy.last_used.get("a"), Some(&42));
        assert!(legacy.cooldowns.is_empty());

        let k = "quota:cli:work";
        let now = now_secs();
        set_cooldown(k, now + 100);
        assert_eq!(cooldown_until(k), Some(now + 100));

        set_cooldown(k, now.saturating_sub(1));
        assert_eq!(cooldown_until(k), None);

        set_cooldown(k, now + 100);
        assert_eq!(cooldown_until(k), Some(now + 100));
        put(
            k,
            &UsageInfo {
                fetched_at: Some(now as i64),
                ..Default::default()
            },
        );
        assert_eq!(cooldown_until(k), None);
    }

    #[test]
    fn get_stale_ignores_ttl() {
        let _home = IsolatedHome::new();
        let k = "quota:cli:stale";
        let old_ts = now_secs().saturating_sub(ttl().max(ENDPOINT_REFRESH_SECS) + 120);
        let usage = UsageInfo {
            fetched_at: Some(old_ts as i64),
            plan_type: Some("g1-pro-tier".into()),
            primary: Some(crate::usage::WindowUsage {
                used_percent: Some(42.5),
                window_minutes: Some(300),
                ..Default::default()
            }),
            ..Default::default()
        };
        put(k, &usage);

        assert!(get(k).is_none(), "expired entry should be None from get");
        let stale = get_stale(k).expect("expired entry should be Some from get_stale");
        assert_eq!(stale.plan_type.as_deref(), Some("g1-pro-tier"));
        assert_eq!(
            stale.primary.as_ref().and_then(|w| w.used_percent),
            Some(42.5)
        );
        assert_eq!(stale.fetched_at, Some(old_ts as i64));
        assert!(get_stale("quota:cli:missing").is_none());
    }
}
