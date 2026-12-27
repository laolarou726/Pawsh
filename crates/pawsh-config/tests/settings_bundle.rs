//! End-to-end integration tests for Pawsh Settings Bundle Export, Validated Import with Preview
//! Diff, Secret Exclusion / P1.5 `SecretRedactor` Scrubbing, Security Caps (Zip-Slip & Zip-Bomb),
//! and Reset All Settings with Automatic Timestamped Backup (`P6.4`).

use pawsh_config::{
    AppConfig, BUNDLE_MANIFEST_FILENAME, BundleEntryKind, BundleError, BundleManifestEntry,
    BundleWarning, CONFIG_SCHEMA_DIRECTIVE, CURRENT_CONFIG_VERSION, ConfigStore, DiffChangeKind,
    LaunchConfig, LaunchConfigsFile, LaunchPaneSpec, LaunchTabSpec, MAX_BUNDLE_SINGLE_ENTRY_BYTES,
    SETTINGS_BUNDLE_FORMAT_VERSION, SettingsBundleManifest, UiDensity, WorkspaceTrustFile,
    apply_settings_bundle_import, export_settings_bundle, inspect_settings_bundle,
    reset_all_settings_with_backup, sha256_hex,
};
use pawsh_core::REDACTED_PLACEHOLDER;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read as _, Write as _};
use std::path::Path;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn build_custom_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, opts).expect("start zip entry");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }
    fs::write(path, buf.into_inner()).expect("write custom zip");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_bundle_export_excludes_secrets_scrubs_launch_env_and_roundtrips_import() {
        let src_dir = TempDir::new().expect("src dir");
        let dst_dir = TempDir::new().expect("dst dir");
        let export_dir = TempDir::new().expect("export dir");

        let src_store = ConfigStore::at_dir(src_dir.path());
        let mut cfg = AppConfig::default();
        cfg.terminal.font_size = 16.5;
        cfg.ui.ui_density = UiDensity::Compact;
        cfg.keybindings.bind("core.new_tab", "ctrl-shift-t");
        cfg.plugins.set_raw(
            "pawsh.ai",
            toml::Value::Table(toml::Table::from_iter([
                (
                    "model".to_string(),
                    toml::Value::String("gpt-5".to_string()),
                ),
                (
                    "api_key".to_string(),
                    toml::Value::String("sk-proj-supersecret1234567890abcdef".to_string()),
                ),
            ])),
        );
        src_store.save_config(&cfg).expect("save src config");

        // Custom theme + launch config with both benign and secret env vars!
        src_store
            .save_theme_file("neon.toml", b"id = \"neon\"\nname = \"Neon\"\n")
            .expect("save theme");

        let mut env = BTreeMap::new();
        env.insert("RUST_LOG".to_string(), "info".to_string());
        env.insert(
            "GITHUB_TOKEN".to_string(),
            "ghp_1234567890abcdef1234567890abcdef".to_string(),
        );
        env.insert(
            "DB_CONN".to_string(),
            "postgres://admin:topsecretpass@db.internal:5432/prod".to_string(),
        );
        let mut launch_file = LaunchConfigsFile::default();
        launch_file
        .upsert(&LaunchConfig {
            name: "dev".to_string(),
            description: "Dev workspace".to_string(),
            tabs: vec![LaunchTabSpec::single_pane(
                Some("Backend".to_string()),
                LaunchPaneSpec {
                    cwd: Some("/workspace/app".to_string()),
                    env,
                    startup_commands: vec![
                        "cargo watch -x run".to_string(),
                        "curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig12345' https://api.example.com".to_string(),
                    ],
                    ..LaunchPaneSpec::default()
                },
            )],
        })
        .expect("upsert launch config");
        src_store
            .save_launch_configs(&launch_file)
            .expect("save launch configs");

        // Sensitive files that MUST NEVER be exported:
        let mut trust = WorkspaceTrustFile::default();
        trust.grant_trust(src_dir.path(), &"a".repeat(64), 1_700_000_000_000);
        src_store
            .save_workspace_trust(&trust)
            .expect("save workspace_trust.json");
        fs::write(src_dir.path().join("vault.key"), b"MASTER-VAULT-SECRET").expect("write vault");
        fs::write(src_dir.path().join("history.redb"), b"private history").expect("write history");

        // Export bundle
        let zip_path = export_dir.path().join("pawsh-backup.zip");
        let summary = export_settings_bundle(&src_store, &zip_path).expect("export bundle");
        assert!(summary.redacted_secret_count >= 4);
        assert!(summary.manifest.entries.iter().all(|e| {
            e.path != "workspace_trust.json" && e.path != "vault.key" && e.path != "history.redb"
        }));

        // Verify raw ZIP entries contain ZERO leaked secret strings!
        let mut archive =
            ZipArchive::new(fs::File::open(&zip_path).expect("open zip")).expect("zip");
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).expect("entry");
            let mut content = String::new();
            f.read_to_string(&mut content).expect("utf8");
            assert!(!content.contains("sk-proj-supersecret"));
            assert!(!content.contains("ghp_1234567890"));
            assert!(!content.contains("topsecretpass"));
            assert!(!content.contains("MASTER-VAULT-SECRET"));
            assert!(!content.contains("eyJhbGciOiJIUzI1NiJ9"));
        }

        // Prepare destination store with different initial settings
        let dst_store = ConfigStore::at_dir(dst_dir.path());
        let mut initial_dst = AppConfig::default();
        initial_dst.terminal.font_size = 12.0;
        dst_store
            .save_config(&initial_dst)
            .expect("save dst config");

        // Inspect bundle -> preview diff BEFORE applying (must NOT mutate disk!)
        let preview = inspect_settings_bundle(&dst_store, &zip_path).expect("inspect bundle");
        assert_eq!(
            preview.manifest.format_version,
            SETTINGS_BUNDLE_FORMAT_VERSION
        );
        assert!(preview.changed_file_count() >= 3);
        assert!(
            preview
                .config_diffs
                .iter()
                .any(|d| d.key_path == "terminal.font_size" && d.change == DiffChangeKind::Changed)
        );
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| matches!(w, BundleWarning::ContainsRedactedPlaceholders { .. }))
        );
        // Disk still untouched!
        assert!(
            (dst_store
                .load_config()
                .expect("dst unchanged")
                .terminal
                .font_size
                - 12.0)
                .abs()
                < f32::EPSILON
        );

        // Apply import -> creates pre-import backup AND updates live config/themes/launch configs!
        let applied = apply_settings_bundle_import(&dst_store, &preview).expect("apply import");
        assert!(applied.backup_path.exists());
        assert!(applied.themes_updated);
        assert!(applied.launch_configs_updated);
        assert!((applied.config.terminal.font_size - 16.5).abs() < f32::EPSILON);
        assert_eq!(applied.config.ui.ui_density, UiDensity::Compact);
        assert!(dst_store.themes_dir().join("neon.toml").exists());

        // Verify benign env var preserved and sensitive env vars scrubbed in imported launch configs.
        let imported_launch = dst_store.load_launch_configs_or_default();
        let dev = imported_launch.find("dev").expect("dev launch config");
        let entries = dev.all_env_entries();
        assert!(entries.contains(&("RUST_LOG".to_string(), "info".to_string())));
        assert!(entries.contains(&("GITHUB_TOKEN".to_string(), REDACTED_PLACEHOLDER.to_string())));
    }

    #[test]
    fn inspect_rejects_zip_slip_disallowed_files_zip_bomb_and_invalid_toml_before_mutating_disk() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        let mut orig = AppConfig::default();
        orig.terminal.font_size = 17.0;
        store.save_config(&orig).expect("save orig");

        // 1. Zip-slip `../evil.toml`
        let slip_zip = dir.path().join("slip.zip");
        build_custom_zip(&slip_zip, &[("../evil.toml", b"bad = 1\n")]);
        assert!(matches!(
            inspect_settings_bundle(&store, &slip_zip),
            Err(BundleError::UnsafeEntryPath(_))
        ));

        // 2. Disallowed secret file (`workspace_trust.json`)
        let trust_zip = dir.path().join("trust.zip");
        build_custom_zip(&trust_zip, &[("workspace_trust.json", b"{}")]);
        assert!(matches!(
            inspect_settings_bundle(&store, &trust_zip),
            Err(BundleError::DisallowedEntry(_))
        ));

        // 3. Zip bomb (> MAX_BUNDLE_SINGLE_ENTRY_BYTES highly compressible spaces)
        let bomb_zip = dir.path().join("bomb.zip");
        let big = vec![
            b' ';
            usize::try_from(MAX_BUNDLE_SINGLE_ENTRY_BYTES).expect("fits in usize") + 1024
        ];
        build_custom_zip(&bomb_zip, &[("config.toml", &big)]);
        assert!(matches!(
            inspect_settings_bundle(&store, &bomb_zip),
            Err(BundleError::ZipBombDetected { .. })
        ));

        // 4. Invalid TOML inside valid manifest checksum -> rejected cleanly!
        let bad_toml = b"[terminal\nbroken = [[\n";
        let manifest = SettingsBundleManifest {
            format_version: SETTINGS_BUNDLE_FORMAT_VERSION,
            pawsh_version: "2.0.0".to_string(),
            config_version: CURRENT_CONFIG_VERSION,
            exported_at_utc: "2026-12-27T00:00:00Z".to_string(),
            redacted_secret_count: 0,
            entries: vec![BundleManifestEntry {
                path: "config.toml".to_string(),
                kind: BundleEntryKind::Config,
                size_bytes: bad_toml.len() as u64,
                sha256: sha256_hex(bad_toml),
            }],
        };
        let manifest_bytes = serde_json::to_vec(&manifest).expect("manifest json");
        let bad_toml_zip = dir.path().join("bad_toml.zip");
        build_custom_zip(
            &bad_toml_zip,
            &[
                (BUNDLE_MANIFEST_FILENAME, &manifest_bytes),
                ("config.toml", bad_toml),
            ],
        );
        assert!(matches!(
            inspect_settings_bundle(&store, &bad_toml_zip),
            Err(BundleError::InvalidToml { .. })
        ));

        // 5. Checksum tampering -> rejected cleanly!
        let tampered_manifest = SettingsBundleManifest {
            entries: vec![BundleManifestEntry {
                path: "config.toml".to_string(),
                kind: BundleEntryKind::Config,
                size_bytes: 20,
                sha256: "0".repeat(64),
            }],
            ..manifest
        };
        let tampered_zip = dir.path().join("tampered.zip");
        build_custom_zip(
            &tampered_zip,
            &[
                (
                    BUNDLE_MANIFEST_FILENAME,
                    &serde_json::to_vec(&tampered_manifest).expect("json"),
                ),
                ("config.toml", b"config_version = 2\n\n"),
            ],
        );
        assert!(matches!(
            inspect_settings_bundle(&store, &tampered_zip),
            Err(BundleError::ChecksumMismatch { .. })
        ));

        // Original config.toml on disk remains completely untouched!
        assert!(
            (store.load_config().expect("orig intact").terminal.font_size - 17.0).abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn inspect_surfaces_v1_migration_and_unknown_key_warnings_and_upgrades_on_apply() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        store
            .save_config(&AppConfig::default())
            .expect("save initial defaults");

        let v1_with_typo = b"config_version = 1\n[terminal]\nfont_size = 19.0\noption_as_alt = true\nunknown_typo = 1\n";
        let manifest = SettingsBundleManifest {
            format_version: SETTINGS_BUNDLE_FORMAT_VERSION,
            pawsh_version: "1.12.0".to_string(),
            config_version: 1,
            exported_at_utc: "2026-12-27T00:00:00Z".to_string(),
            redacted_secret_count: 0,
            entries: vec![BundleManifestEntry {
                path: "config.toml".to_string(),
                kind: BundleEntryKind::Config,
                size_bytes: v1_with_typo.len() as u64,
                sha256: sha256_hex(v1_with_typo),
            }],
        };
        let zip_path = dir.path().join("v1-bundle.zip");
        build_custom_zip(
            &zip_path,
            &[
                (
                    BUNDLE_MANIFEST_FILENAME,
                    &serde_json::to_vec(&manifest).expect("manifest json"),
                ),
                ("config.toml", v1_with_typo),
            ],
        );

        let preview = inspect_settings_bundle(&store, &zip_path).expect("inspect v1 bundle");
        assert_eq!(preview.migration_versions, Some((1, 2)));
        assert_eq!(preview.unknown_keys.keys, vec!["terminal.unknown_typo"]);
        assert!(preview.warnings.iter().any(|w| matches!(
            w,
            BundleWarning::WillMigrateConfig {
                from_version: 1,
                to_version: 2
            }
        )));
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| matches!(w, BundleWarning::UnknownKeys(_)))
        );

        let applied = apply_settings_bundle_import(&store, &preview).expect("apply v1 bundle");
        assert_eq!(applied.config.config_version, CURRENT_CONFIG_VERSION);
        assert!((applied.config.terminal.font_size - 19.0).abs() < f32::EPSILON);
        assert_eq!(
            applied.config.terminal.option_as_alt,
            pawsh_config::OptionAsAlt::Both
        );
        let persisted = fs::read_to_string(store.config_path()).expect("read migrated config");
        assert!(persisted.starts_with(CONFIG_SCHEMA_DIRECTIVE));
        assert!(persisted.contains("config_version = 2"));
    }

    #[test]
    fn reset_all_settings_creates_timestamped_backup_and_restores_v2_defaults_with_schema() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        let mut custom = AppConfig::default();
        custom.terminal.font_size = 24.0;
        custom.ui.ui_density = UiDensity::Compact;
        store.save_config(&custom).expect("save custom");
        let before_raw = fs::read_to_string(store.config_path()).expect("read before");

        let result = reset_all_settings_with_backup(&store).expect("reset with backup");
        assert_eq!(result.config, AppConfig::default());
        let backup = result.backup_path.expect("pre-reset backup created");
        assert!(backup.exists());
        assert_eq!(
            fs::read_to_string(&backup).expect("read backup"),
            before_raw
        );

        let after_raw = fs::read_to_string(store.config_path()).expect("read after reset");
        assert!(after_raw.starts_with(CONFIG_SCHEMA_DIRECTIVE));
        assert!(after_raw.contains("config_version = 2"));
        assert!(
            (store
                .load_config()
                .expect("reload defaults")
                .terminal
                .font_size
                - AppConfig::default().terminal.font_size)
                .abs()
                < f32::EPSILON
        );
    }

    #[test]
    fn import_over_corrupt_config_and_launch_configs_succeeds_and_preserves_broken_files_in_backup()
    {
        let src_dir = TempDir::new().expect("src dir");
        let dst_dir = TempDir::new().expect("dst dir");
        let export_dir = TempDir::new().expect("export dir");

        let src_store = ConfigStore::at_dir(src_dir.path());
        let mut good_cfg = AppConfig::default();
        good_cfg.terminal.font_size = 15.5;
        src_store.save_config(&good_cfg).expect("save good config");

        let zip_path = export_dir.path().join("recovery-restore.zip");
        export_settings_bundle(&src_store, &zip_path).expect("export valid bundle");

        // Destination has broken config.toml (containing a secret token!) and broken launch_configs.toml
        let dst_store = ConfigStore::at_dir(dst_dir.path());
        let corrupt_config = "[terminal\nbroken_token = \"ghp_1234567890abcdef1234567890abcdef\"\n";
        let corrupt_launch = "[[configs\ncommand = \"curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig12345'\"\n";
        fs::write(dst_store.config_path(), corrupt_config).expect("write corrupt config");
        fs::write(dst_store.launch_configs_path(), corrupt_launch)
            .expect("write corrupt launch_configs");
        // Put store into recovery mode as would happen on startup
        let _ = dst_store
            .load_config()
            .expect_err("corrupt config enters recovery");
        assert!(dst_store.is_in_recovery());

        let preview = inspect_settings_bundle(&dst_store, &zip_path).expect("inspect succeeds");
        let applied = apply_settings_bundle_import(&dst_store, &preview)
            .expect("applying valid bundle over corrupt files must succeed");
        assert!(!dst_store.is_in_recovery());
        assert!((applied.config.terminal.font_size - 15.5).abs() < f32::EPSILON);
        assert!(applied.backup_path.exists());

        // Pre-import backup archive must contain the broken files with secrets scrubbed!
        let mut backup_zip = ZipArchive::new(fs::File::open(&applied.backup_path).expect("open"))
            .expect("backup zip valid");
        let mut backed_up_config = String::new();
        backup_zip
            .by_name("config.toml")
            .expect("corrupt config archived")
            .read_to_string(&mut backed_up_config)
            .expect("utf8");
        assert!(backed_up_config.contains("[terminal"));
        assert!(!backed_up_config.contains("ghp_1234567890"));
        assert!(backed_up_config.contains("[REDACTED_GITHUB_TOKEN]"));

        let mut backed_up_launch = String::new();
        backup_zip
            .by_name("launch_configs.toml")
            .expect("corrupt launch_configs archived")
            .read_to_string(&mut backed_up_launch)
            .expect("utf8");
        assert!(backed_up_launch.contains("[[configs"));
        assert!(!backed_up_launch.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(backed_up_launch.contains("[REDACTED_TOKEN]"));
    }

    #[test]
    fn export_scrubs_secrets_in_profiles_keybindings_and_themes_and_enforces_entry_size_cap() {
        let dir = TempDir::new().expect("dir");
        let export_dir = TempDir::new().expect("export dir");
        let store = ConfigStore::at_dir(dir.path());
        store
            .save_config(&AppConfig::default())
            .expect("save config");

        // Standalone profiles.toml and profiles/prod.toml with sensitive keys & token values
        fs::write(
            store.root_dir().join("profiles.toml"),
            r#"
[profiles.dev]
name = "Dev"
api_key = "super-secret-profile-key"
[profiles.dev.env]
RUST_LOG = "debug"
GITHUB_TOKEN = "ghp_1234567890abcdef1234567890abcdef"
"#,
        )
        .expect("write profiles.toml");
        let profiles_dir = store.root_dir().join("profiles");
        fs::create_dir_all(&profiles_dir).expect("mkdir profiles");
        fs::write(
            profiles_dir.join("prod.toml"),
            r#"
name = "Prod"
db_url = "postgres://root:prodpass123@db.prod:5432/app"
password = "plaintext-profile-password"
"#,
        )
        .expect("write profiles/prod.toml");

        // Standalone keybindings.toml and themes/custom.toml with benign values + a leaked token
        fs::write(
            store.root_dir().join("keybindings.toml"),
            "key = \"ctrl-shift-t\"\nleaked = \"sk-proj-leakedkeybindingsecret1234567890\"\n",
        )
        .expect("write keybindings.toml");
        store
            .save_theme_file(
                "custom.toml",
                b"id = \"custom\"\ntoken = \"#ff00aa\"\ncomment = \"ghp_abcdef1234567890abcdef1234567890abcd\"\n",
            )
            .expect("save custom theme");

        let zip_path = export_dir.path().join("scrubbed.zip");
        let summary = export_settings_bundle(&store, &zip_path).expect("export scrubbed");
        assert!(
            summary.redacted_secret_count >= 6,
            "expected >= 6 redactions across profiles/keybindings/themes, got {}",
            summary.redacted_secret_count
        );

        let mut archive =
            ZipArchive::new(fs::File::open(&zip_path).expect("open zip")).expect("zip");
        let mut combined = String::new();
        for i in 0..archive.len() {
            let mut f = archive.by_index(i).expect("entry");
            let mut content = String::new();
            f.read_to_string(&mut content).expect("utf8");
            combined.push_str(&content);
        }
        assert!(!combined.contains("super-secret-profile-key"));
        assert!(!combined.contains("ghp_1234567890"));
        assert!(!combined.contains("prodpass123"));
        assert!(!combined.contains("plaintext-profile-password"));
        assert!(!combined.contains("sk-proj-leakedkeybindingsecret"));
        assert!(!combined.contains("ghp_abcdef1234567890"));
        // Benign values (including `key = "ctrl-shift-t"` and theme color `token = "#ff00aa"`) stay intact!
        assert!(combined.contains("RUST_LOG = \"debug\""));
        assert!(combined.contains("key = \"ctrl-shift-t\""));
        assert!(combined.contains("token = \"#ff00aa\""));

        // Oversized config.toml (> MAX_BUNDLE_SINGLE_ENTRY_BYTES) must be rejected before reading.
        let oversized =
            vec![b' '; usize::try_from(MAX_BUNDLE_SINGLE_ENTRY_BYTES).expect("fits") + 64];
        fs::write(store.config_path(), oversized).expect("write oversized config");
        let oversized_zip = export_dir.path().join("oversized.zip");
        assert!(matches!(
            export_settings_bundle(&store, &oversized_zip),
            Err(BundleError::ZipBombDetected { path }) if path == "config.toml"
        ));
    }
}
