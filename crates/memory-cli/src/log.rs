//! Verbose logging: stderr + optional daily files under `~/.hippo/logs`.

use chrono::{Local, NaiveDate};
use memory_core::{default_logs_dir, parse_bool_env, Config};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

const LOG_PREFIX: &str = "hippo";
const RETENTION_DAYS: i64 = 7;

/// Holds the non-blocking file writer guard so logs flush on drop.
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Resolve whether verbose logging is on from an optional config path and env.
///
/// Config load failures are ignored: `HIPPO_VERBOSE` alone is enough.
/// When the config loads, `HIPPO_VERBOSE` is already applied via [`Config::apply_env`].
pub fn resolve_verbose(config_path: Option<&Path>) -> bool {
    if let Ok(cfg) = Config::load(config_path) {
        return cfg.log.verbose;
    }
    std::env::var("HIPPO_VERBOSE")
        .ok()
        .and_then(|v| parse_bool_env(&v))
        .unwrap_or(false)
}

/// Install the global tracing subscriber. Returns a guard that must be kept alive.
pub fn init(verbose: bool) -> LogGuard {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(if verbose { "debug" } else { "info" }));

    let stderr_layer = fmt::layer().with_writer(io::stderr);

    if !verbose {
        tracing_subscriber::registry()
            .with(filter)
            .with(stderr_layer)
            .init();
        return LogGuard { _file: None };
    }

    let Some(dir) = default_logs_dir() else {
        eprintln!("hippo: verbose logging requested but no home directory; stderr only");
        tracing_subscriber::registry()
            .with(filter)
            .with(stderr_layer)
            .init();
        return LogGuard { _file: None };
    };

    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!(
            "hippo: verbose logging: could not create {}: {e}; stderr only",
            dir.display()
        );
        tracing_subscriber::registry()
            .with(filter)
            .with(stderr_layer)
            .init();
        return LogGuard { _file: None };
    }

    prune_old_logs(&dir, Local::now().date_naive(), RETENTION_DAYS);
    spawn_midnight_pruner(dir.clone());

    let appender = tracing_appender::rolling::daily(&dir, LOG_PREFIX);
    let (file_writer, guard) = tracing_appender::non_blocking(appender);
    let file_layer = fmt::layer().with_ansi(false).with_writer(file_writer);

    tracing_subscriber::registry()
        .with(filter)
        .with(stderr_layer)
        .with(file_layer)
        .init();

    tracing::info!(dir = %dir.display(), "verbose logging enabled");
    LogGuard { _file: Some(guard) }
}

/// Delete `hippo.YYYY-MM-DD` files older than `keep_days` before `today`.
pub fn prune_old_logs(dir: &Path, today: NaiveDate, keep_days: i64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let cutoff = today - chrono::Duration::days(keep_days);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(date) = parse_log_filename(name) else {
            continue;
        };
        if date < cutoff {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn parse_log_filename(name: &str) -> Option<NaiveDate> {
    let rest = name.strip_prefix(&format!("{LOG_PREFIX}."))?;
    NaiveDate::parse_from_str(rest, "%Y-%m-%d").ok()
}

fn spawn_midnight_pruner(dir: PathBuf) {
    std::thread::Builder::new()
        .name("hippo-log-prune".into())
        .spawn(move || loop {
            let sleep_for = duration_until_after_midnight();
            std::thread::sleep(sleep_for);
            prune_old_logs(&dir, Local::now().date_naive(), RETENTION_DAYS);
        })
        .ok();
}

fn duration_until_after_midnight() -> Duration {
    let now = Local::now();
    let tomorrow = (now.date_naive() + chrono::Duration::days(1))
        .and_hms_opt(0, 0, 5)
        .expect("valid midnight+5s");
    let Some(tomorrow) = tomorrow.and_local_timezone(Local).single() else {
        return Duration::from_secs(3600);
    };
    let delta = tomorrow.signed_duration_since(now);
    Duration::from_secs(delta.num_seconds().max(1) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;

    #[test]
    fn prune_keeps_seven_days_drops_older() {
        let dir = tempfile::tempdir().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 3, 18).unwrap();
        for days_ago in [0, 3, 6, 7, 8, 30] {
            let d = today - ChronoDuration::days(days_ago);
            let path = dir.path().join(format!("{LOG_PREFIX}.{d}"));
            std::fs::write(&path, "x").unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "keep").unwrap();
        std::fs::write(dir.path().join("hippo.not-a-date"), "keep").unwrap();

        prune_old_logs(dir.path(), today, RETENTION_DAYS);

        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "hippo.2026-03-11".to_string(), // 7 days ago — kept (cutoff is exclusive <)
                "hippo.2026-03-12".to_string(),
                "hippo.2026-03-15".to_string(),
                "hippo.2026-03-18".to_string(),
                "hippo.not-a-date".to_string(),
                "notes.txt".to_string(),
            ]
        );
    }

    #[test]
    fn parse_log_filename_accepts_dated_prefix() {
        assert_eq!(
            parse_log_filename("hippo.2026-03-18"),
            Some(NaiveDate::from_ymd_opt(2026, 3, 18).unwrap())
        );
        assert!(parse_log_filename("hippo.log").is_none());
        assert!(parse_log_filename("other.2026-03-18").is_none());
    }
}
