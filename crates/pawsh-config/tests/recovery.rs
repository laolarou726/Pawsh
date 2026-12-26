//! End-to-end integration tests for `config.toml` backup, pruning, read-only recovery mode,
//! explicit reset/reload flows, and hot-reload preservation of last-known-good configuration.

use pawsh_config::{
    AppConfig, CONFIG_BACKUP_PREFIX, ConfigError, ConfigStore, ConfigWatchEvent,
    ConfigWatchOptions, ConfigWatchState, MAX_BROKEN_CONFIG_BACKUPS, list_broken_config_backups,
};
use std::fs;
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_load_creates_backup_enters_recovery_and_refuses_save_config() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::at_dir(dir.path());
        let broken_body = "[terminal]\nfont_size = 15.0\nbad_key = [unclosed\n";
        fs::write(store.config_path(), broken_body).expect("write corrupt config.toml");

        let err = store
            .load_config()
            .expect_err("corrupt config.toml must fail to load");
        assert!(matches!(err, ConfigError::TomlDeserialize(_)));
        assert!(store.is_in_recovery());

        let recovery = store.recovery_state().expect("recovery state populated");
        assert_eq!(recovery.config_path, store.config_path());
        assert_eq!(recovery.error_line, Some(3));
        assert!(recovery.error_column.is_some());
        assert_ne!(recovery.error_message, "");

        let backup_path = recovery.backup_path.expect("backup path created");
        assert!(backup_path.exists());
        let backup_name = backup_path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("backup file name");
        assert!(
            backup_name.starts_with(CONFIG_BACKUP_PREFIX),
            "unexpected backup filename: {backup_name}"
        );
        assert_eq!(
            fs::read_to_string(&backup_path).expect("read backup"),
            broken_body
        );

        // `save_config` MUST refuse to overwrite `config.toml` while in recovery mode.
        let mut attempted = AppConfig::default();
        attempted.terminal.font_size = 20.0;
        let save_err = store
            .save_config(&attempted)
            .expect_err("save_config must be refused while in recovery");
        assert!(matches!(
            save_err,
            ConfigError::ReadOnlyRecovery { ref path, ref backup_path, .. }
                if path == &store.config_path() && backup_path.is_some()
        ));

        // User's original broken file on disk remains completely untouched.
        assert_eq!(
            fs::read_to_string(store.config_path()).expect("read untouched broken file"),
            broken_body
        );
    }

    #[test]
    fn more_than_five_corrupt_loads_prune_to_last_five_backups() {
        let dir = TempDir::new().expect("temp dir");

        for attempt in 0..8usize {
            let store = ConfigStore::at_dir(dir.path());
            let body = format!("[terminal]\nbroken_{attempt} = [[\n");
            fs::write(store.config_path(), &body).expect("write corrupt config");
            let _ = store.load_config().expect_err("must fail parse");
        }

        let backups = list_broken_config_backups(dir.path()).expect("list backups");
        assert_eq!(backups.len(), MAX_BROKEN_CONFIG_BACKUPS);
        let contents: Vec<String> = backups
            .iter()
            .map(|p| fs::read_to_string(p).expect("read backup"))
            .collect();
        for (idx, body) in contents.iter().enumerate() {
            let expected_attempt = idx + 3;
            assert!(
                body.contains(&format!("broken_{expected_attempt}")),
                "expected backup slot {idx} to hold attempt {expected_attempt}, got {body:?}"
            );
        }
    }

    #[test]
    fn reset_to_defaults_exits_recovery_preserves_backup_and_writes_valid_defaults() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::at_dir(dir.path());
        let broken_body = "[terminal]\nfont_size = \"oops\"\n";
        fs::write(store.config_path(), broken_body).expect("write broken config");

        let _ = store.load_config().expect_err("must enter recovery");
        let recovery = store.recovery_state().expect("recovery active");
        assert_eq!(recovery.error_line, Some(2));
        assert_eq!(recovery.error_column, Some(13));
        let backup_path = recovery.backup_path.expect("backup created");

        let defaults = store
            .reset_to_defaults()
            .expect("reset_to_defaults must succeed");
        assert_eq!(defaults, AppConfig::default());
        assert!(!store.is_in_recovery());
        assert!(store.recovery_state().is_none());

        // Backup file MUST still exist with original broken contents.
        assert!(backup_path.exists());
        assert_eq!(
            fs::read_to_string(&backup_path).expect("read preserved backup"),
            broken_body
        );

        // Disk now holds clean valid defaults and subsequent saves succeed.
        let reloaded = store.load_config().expect("load defaults after reset");
        assert_eq!(reloaded, AppConfig::default());
        let mut updated = reloaded;
        updated.terminal.font_size = 16.5;
        store
            .save_config(&updated)
            .expect("save_config must succeed after exiting recovery");
        assert_eq!(
            store
                .load_config()
                .expect("reload updated")
                .terminal
                .font_size,
            16.5
        );
    }

    #[test]
    fn reload_after_fix_updates_error_until_fixed_then_exits_recovery_and_loads_config() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::at_dir(dir.path());
        fs::write(store.config_path(), "[terminal]\nbroken = [[\n").expect("write first error");

        let _ = store.load_config().expect_err("initial corrupt load");
        let initial_rec = store.recovery_state().expect("initial recovery");
        assert_eq!(initial_rec.error_line, Some(2));

        // User edits file but introduces a different error on line 4.
        fs::write(
            store.config_path(),
            "# comment\n\n[terminal]\nfont_size = \"bad\"\n",
        )
        .expect("write second error");
        let _ = store
            .reload_after_fix()
            .expect_err("reload with error on line 4 must remain in recovery");
        assert!(store.is_in_recovery());
        let updated_rec = store.recovery_state().expect("updated recovery");
        assert_eq!(updated_rec.error_line, Some(4));
        assert_eq!(updated_rec.error_column, Some(13));

        // Still refuses saves.
        assert!(matches!(
            store.save_config(&AppConfig::default()),
            Err(ConfigError::ReadOnlyRecovery { .. })
        ));

        // User fixes config.toml -> reload_after_fix exits recovery and loads fixed config.
        fs::write(store.config_path(), "[terminal]\nfont_size = 19.0\n").expect("write valid fix");
        let fixed = store
            .reload_after_fix()
            .expect("reload after valid fix must succeed");
        assert_eq!(fixed.terminal.font_size, 19.0);
        assert!(!store.is_in_recovery());
        assert!(store.recovery_state().is_none());

        // Saves are re-enabled after exiting recovery.
        store
            .save_config(&fixed)
            .expect("save_config succeeds once recovered");
    }

    #[test]
    fn hot_reload_invalid_edit_preserves_last_good_config_enters_recovery_and_auto_recovers() {
        let dir = TempDir::new().expect("temp dir");
        let store = ConfigStore::at_dir(dir.path());
        let mut initial = AppConfig::default();
        initial.terminal.font_size = 17.5;
        store
            .save_config(&initial)
            .expect("save initial good config");

        let opts = ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(100),
            watch_themes: false,
        };
        let mut watcher = ConfigWatchState::new(store.clone(), &initial, opts);
        let t0 = Instant::now();

        // External corrupt edit on line 3.
        let corrupt = "[terminal]\nfont_size = 17.5\ncursor_style = [oops\n";
        fs::write(store.config_path(), corrupt).expect("write corrupt edit");
        assert_eq!(watcher.poll_once(t0), Vec::new());
        let events = watcher.poll_once(t0 + Duration::from_millis(150));
        assert_eq!(events.len(), 1);

        match &events[0] {
            ConfigWatchEvent::ReloadFailed {
                path,
                error,
                recovery,
            } => {
                assert_eq!(path, &store.config_path());
                assert_ne!(error, "");
                assert_eq!(recovery.error_line, Some(3));
                assert!(recovery.error_column.is_some());
                let backup = recovery
                    .backup_path
                    .as_ref()
                    .expect("hot-reload failure creates backup");
                assert!(backup.exists());
                assert_eq!(fs::read_to_string(backup).expect("read backup"), corrupt);
            }
            other => panic!("expected ReloadFailed, got {other:?}"),
        }

        // Last-known-good config MUST stay at 17.5 (NOT defaults!) and store MUST refuse saves.
        assert_eq!(watcher.last_known_good().terminal.font_size, 17.5);
        assert!(store.is_in_recovery());
        assert!(matches!(
            store.save_config(&AppConfig::default()),
            Err(ConfigError::ReadOnlyRecovery { .. })
        ));
        assert_eq!(
            fs::read_to_string(store.config_path()).expect("corrupt file untouched"),
            corrupt
        );

        // User fixes config.toml on disk -> hot-reload automatically exits recovery & applies new config!
        fs::write(store.config_path(), "[terminal]\nfont_size = 21.0\n").expect("write valid fix");
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(watcher.poll_once(t1), Vec::new());
        let recovered = watcher.poll_once(t1 + Duration::from_millis(150));
        assert_eq!(recovered.len(), 1);
        match &recovered[0] {
            ConfigWatchEvent::ConfigReloaded(cfg) => assert_eq!(cfg.terminal.font_size, 21.0),
            other => panic!("expected ConfigReloaded, got {other:?}"),
        }
        assert!(!store.is_in_recovery());
        assert_eq!(watcher.last_known_good().terminal.font_size, 21.0);
        store
            .save_config(watcher.last_known_good())
            .expect("save_config works again after hot-reload recovery");
    }
}
