use super::*;
use crate::i18n::CoreKey;

const DEMO_EN: TranslationBundle = TranslationBundle::new(
    "demo",
    Locale::En,
    &[
        ("title", "Demo Title"),
        ("only_en", "English Only"),
        ("greet", "Hello, {name}! ({count} items)"),
    ],
);

const DEMO_ZH: TranslationBundle = TranslationBundle::new(
    "demo",
    Locale::ZhCn,
    &[
        ("title", "示例标题"),
        ("greet", "你好，{name}！（共 {count} 项）"),
    ],
);

#[test]
fn registry_lookup_fallback_hot_swap_and_unregister() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let owner = PluginId::new("test.demo");
    reg.register_bundles(&owner, &[DEMO_EN, DEMO_ZH]);

    assert_eq!(reg.t("core.preferences"), "Preferences");
    assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");
    assert_eq!(reg.t("demo.title"), "Demo Title");
    assert_eq!(reg.t("demo.only_en"), "English Only");
    assert_eq!(
        reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
        "Hello, Pawsh! (3 items)"
    );

    let snap_en = reg.snapshot();
    let rev_before = reg.revision();
    let rev_after = reg.set_locale(Locale::ZhCn);
    assert!(rev_after > rev_before);
    assert_eq!(reg.locale(), Locale::ZhCn);

    // set_locale shares the exact same `Arc<CatalogTables>` with zero rebuild!
    let snap_zh = reg.snapshot();
    assert!(Arc::ptr_eq(&snap_en.tables, &snap_zh.tables));

    // Live switch to zh-CN
    assert_eq!(reg.t("core.preferences"), "偏好设置");
    assert_eq!(reg.msg(CoreKey::Preferences), "偏好设置");
    assert_eq!(reg.t("demo.title"), "示例标题");
    // Missing zh-CN entry falls back cleanly to English
    assert_eq!(reg.t("demo.only_en"), "English Only");
    // Missing everywhere falls back to raw key
    assert_eq!(reg.t_static("missing.key"), "missing.key");
    assert_eq!(
        reg.t_args("demo.greet", &[("name", "Pawsh"), ("count", "3")]),
        "你好，Pawsh！（共 3 项）"
    );

    // Unregister purges plugin translations while retaining Core bundles
    reg.unregister_owner(&owner);
    assert_eq!(reg.t("demo.title"), "demo.title");
    assert_eq!(reg.t("core.preferences"), "偏好设置");
}

#[test]
fn dynamic_synthetic_locale_folder_loading_and_bcp47_fallback_chain() {
    let tmp = tempfile::tempdir().unwrap();

    // Synthetic French (`fr`) pack overriding two Core messages and adding a plural message.
    std::fs::create_dir_all(tmp.path().join("fr")).unwrap();
    std::fs::write(
        tmp.path().join("fr/core.ftl"),
        r"
core-preferences = Préférences
core-status-reconnecting = Reconnexion (#{ $attempt })…
demo-tabs = { $count ->
[one] { $count } onglet
   *[other] { $count } onglets
}
",
    )
    .unwrap();

    // Synthetic `zh` + `zh-HK` packs demonstrating `zh-HK -> zh -> en` fallback chain.
    std::fs::create_dir_all(tmp.path().join("zh")).unwrap();
    std::fs::write(
        tmp.path().join("zh/core.ftl"),
        "core-preferences = 通用中文偏好\n",
    )
    .unwrap();
    std::fs::create_dir_all(tmp.path().join("zh-HK")).unwrap();
    std::fs::write(
        tmp.path().join("zh-HK/core.ftl"),
        "core-action-save = 儲存\n",
    )
    .unwrap();

    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let pack_owner = PluginId::new("community.langpack");
    let loaded = reg
        .load_locales_from_dir(&pack_owner, tmp.path(), false)
        .unwrap();
    assert_eq!(loaded.len(), 3);

    let fr = Locale::from_bcp47("fr").unwrap();
    let zh_hk = Locale::from_bcp47("zh-HK").unwrap();
    assert!(reg.available_locales().contains(&fr));
    assert!(reg.available_locales().contains(&zh_hk));

    // Switch to French (`fr`) without modifying Locale Rust code!
    reg.set_locale(fr);
    assert_eq!(reg.msg(CoreKey::Preferences), "Préférences");
    assert_eq!(reg.t("core.preferences"), "Préférences");
    assert_eq!(
        reg.fmt(CoreKey::status_reconnecting(3usize)),
        "Reconnexion (#3)…"
    );
    // Key missing in `fr` automatically falls back to English (`en`)!
    assert_eq!(reg.msg(CoreKey::ActionSave), "Save");
    assert_eq!(reg.t("core.action.close"), "Close");
    // Fluent plural selector works in French via `t_format` and `t_args`!
    assert_eq!(
        reg.t_format("demo.tabs", &[("count", FormatArg::from(1usize))]),
        "1 onglet"
    );
    assert_eq!(reg.t_args("demo.tabs", &[("count", "4")]), "4 onglets");

    // Switch to `zh-HK`: verifies 3-level `zh-HK -> zh -> en` BCP-47 fallback chain!
    reg.set_locale(zh_hk);
    // 1. Defined in `zh-HK` -> uses `zh-HK`.
    assert_eq!(reg.msg(CoreKey::ActionSave), "儲存");
    // 2. Missing in `zh-HK`, defined in `zh` -> falls back to `zh`.
    assert_eq!(reg.msg(CoreKey::Preferences), "通用中文偏好");
    // 3. Missing in both `zh-HK` and `zh` -> falls back to `en`.
    assert_eq!(reg.msg(CoreKey::ActionClose), "Close");
}

#[test]
fn dynamic_bundle_validates_and_interpolates_unknown_placeholders_safely() {
    let reg = I18nRegistry::new();
    let owner = PluginId::new("dyn.plugin");
    assert_eq!(
        reg.register_dynamic_bundle(&owner, Locale::En, "bad ns", vec![]),
        Err(I18nError::InvalidNamespace("bad ns".to_string()))
    );
    assert_eq!(
        reg.register_dynamic_bundle(
            &owner,
            Locale::En,
            "dyn",
            vec![("   ".to_string(), "val".to_string())]
        ),
        Err(I18nError::EmptyKey)
    );

    reg.register_dynamic_bundle(
        &owner,
        Locale::En,
        "dyn",
        vec![("msg".to_string(), "Hello {user} {unknown}".to_string())],
    )
    .unwrap();
    assert_eq!(
        reg.t_args("dyn.msg", &[("user", "alice")]),
        "Hello alice {unknown}"
    );
}

#[test]
fn dynamic_override_beats_typed_static_fast_path_and_clears_on_unregister() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    assert!(!reg.snapshot().has_overrides());
    assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");

    let ext = PluginId::new("ext.langpack");
    reg.register_dynamic_bundle(
        &ext,
        Locale::En,
        "core",
        vec![("preferences".to_string(), "Settings Override".to_string())],
    )
    .unwrap();
    assert!(reg.snapshot().has_overrides());
    assert_eq!(reg.msg(CoreKey::Preferences), "Settings Override");
    // Non-overridden zh-CN stays zh-CN!
    reg.set_locale(Locale::ZhCn);
    assert_eq!(reg.msg(CoreKey::Preferences), "偏好设置");

    reg.set_locale(Locale::En);
    reg.unregister_owner(&ext);
    assert!(!reg.snapshot().has_overrides());
    assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");
}

#[test]
fn multi_window_leases_and_scopes_prevent_cross_window_purge() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let plugin = PluginId::new("pawsh.demo");

    // Unscoped identical-bundle multi-window lease invariants:
    reg.register_bundles(&plugin, &[DEMO_EN, DEMO_ZH]);
    let rev1 = reg.revision();
    // Second window registers identical static bundles -> bumps lease, 0 rebuild!
    reg.register_bundles(&plugin, &[DEMO_EN, DEMO_ZH]);
    assert_eq!(reg.revision(), rev1);

    // Window 2 closes -> decrements lease, Window 1 keeps translations!
    reg.unregister_owner(&plugin);
    assert_eq!(reg.t("demo.title"), "Demo Title");

    // Window 1 closes -> final lease drops, translations purged!
    reg.unregister_owner(&plugin);
    assert_eq!(reg.t("demo.title"), "demo.title");

    // Explicit scoped multi-window isolation:
    let win1 = reg.alloc_scope();
    let win2 = reg.alloc_scope();
    reg.register_scoped_bundles(win1, &plugin, &[DEMO_EN, DEMO_ZH]);
    reg.register_scoped_bundles(win2, &plugin, &[DEMO_EN, DEMO_ZH]);

    reg.unregister_scope(win2);
    assert_eq!(reg.t("demo.title"), "Demo Title");
    reg.unregister_scoped_owner(win1, &plugin);
    assert_eq!(reg.t("demo.title"), "demo.title");
}

#[test]
fn batch_commits_once_and_get_parts_avoids_format_alloc() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let rev_before = reg.revision();
    reg.batch(|tx| {
        tx.register_bundles(&PluginId::new("p1"), &[DEMO_EN, DEMO_ZH])
            .set_locale(Locale::ZhCn);
    });
    assert_eq!(reg.revision(), rev_before + 1);
    let snap = reg.snapshot();
    assert_eq!(snap.locale(), Locale::ZhCn);
    assert_eq!(
        snap.get_parts(&["demo", ".", "title"]).as_deref(),
        Some("示例标题")
    );
    assert_eq!(
        snap.get_parts(&["core.", "status.", "connected"])
            .as_deref(),
        Some("已连接")
    );
    assert_eq!(
        snap.fmt(CoreKey::status_reconnecting(4usize)),
        "正在重连 (#4)…"
    );
    assert_eq!(snap.fmt(CoreKey::status_error("timeout")), "错误 · timeout");
}

#[test]
fn keys_for_owner_deduplicates_across_locales_and_respects_scoped_unregister() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let owner = PluginId::new("pawsh.demo_keys");
    let unknown = PluginId::new("pawsh.unknown");

    assert!(reg.snapshot().keys_for_owner(&unknown).next().is_none());

    let win1 = reg.alloc_scope();
    let win2 = reg.alloc_scope();
    reg.register_scoped_bundles(win1, &owner, &[DEMO_EN, DEMO_ZH]);
    reg.register_scoped_bundles(win2, &owner, &[DEMO_EN, DEMO_ZH]);
    reg.register_scoped_dynamic_bundle(
        win1,
        &owner,
        Locale::En,
        "demo",
        vec![
            ("title".to_string(), "Override Title".to_string()),
            ("dynamic_only".to_string(), "Dynamic Value".to_string()),
        ],
    )
    .unwrap();

    let keys: Vec<String> = reg
        .snapshot()
        .keys_for_owner(&owner)
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        keys,
        vec![
            "demo.title",
            "demo.only_en",
            "demo.greet",
            "demo.dynamic_only"
        ]
    );

    // Unregistering win1 removes dynamic_only while keeping static keys alive for win2.
    reg.unregister_scope(win1);
    let remaining: Vec<String> = reg
        .snapshot()
        .keys_for_owner(&owner)
        .map(ToString::to_string)
        .collect();
    assert_eq!(remaining, vec!["demo.title", "demo.only_en", "demo.greet"]);

    // Unregistering win2 removes the owner cleanly.
    reg.unregister_scope(win2);
    assert!(reg.snapshot().keys_for_owner(&owner).next().is_none());
}

#[test]
fn embedded_non_builtin_bundle_registers_into_available_and_concat_bundles_preserves_all() {
    const EO_KEYS: &[(&str, &str)] = &[("eo_demo.greeting", "eo_demo-greeting")];
    const EO_BUNDLE: TranslationBundle = TranslationBundle::from_fluent_tag_with_name(
        "eo_demo",
        "eo",
        Some("Esperanto"),
        "eo_demo-greeting = Saluton, { $name }!\n",
        EO_KEYS,
    );
    const EO_SLICE: &[TranslationBundle] = &[EO_BUNDLE];
    const COMBINED: &[TranslationBundle] = crate::concat_bundles!(CORE_BUNDLES, EO_SLICE);

    assert_eq!(COMBINED.len(), CORE_BUNDLES.len() + 1);

    let reg = I18nRegistry::with_global_locale_registration(Locale::En);
    reg.register_bundles(&PluginId::new("test.eo_embedded"), COMBINED);

    let eo = Locale::from_bcp47("eo").unwrap();
    assert_eq!(eo.native_name(), "Esperanto");
    assert!(
        Locale::available().contains(&eo),
        "staging embedded non-builtin bundle into global-registration registry must expose it in Locale::available()"
    );
    assert!(reg.available_locales().contains(&eo));

    reg.set_locale(eo);
    assert_eq!(
        reg.t_args("eo_demo.greeting", &[("name", "Pawsh")]),
        "Saluton, Pawsh!"
    );
    // Keys missing in Esperanto fall back to English cleanly.
    assert_eq!(reg.msg(CoreKey::Preferences), "Preferences");
}

#[test]
fn load_locales_from_dir_enforces_size_bounds_and_rejects_symlinks() {
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    let owner = PluginId::new("test.untrusted_pack");

    // 1. Oversized .ftl file (> MAX_FTL_FILE_BYTES) is rejected with IoError.
    let tmp_big_ftl = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp_big_ftl.path().join("de")).unwrap();
    let oversized_len = usize::try_from(MAX_FTL_FILE_BYTES).unwrap() + 64;
    let mut big_content = String::with_capacity(oversized_len + 32);
    big_content.push_str("core-preferences = ");
    big_content.extend(std::iter::repeat_n('a', oversized_len));
    big_content.push('\n');
    std::fs::write(tmp_big_ftl.path().join("de/core.ftl"), &big_content).unwrap();

    let err = reg
        .load_locales_from_dir(&owner, tmp_big_ftl.path(), false)
        .unwrap_err();
    assert!(
        matches!(err, I18nError::IoError { ref detail, .. } if detail.contains("maximum allowed size")),
        "expected oversized .ftl rejection, got {err:?}"
    );

    // 2. Oversized locale.toml (> MAX_LOCALE_META_BYTES) is rejected by load_locales_from_dir
    //    and safely ignored by Locale::discover_tags_in_dir.
    let tmp_big_meta = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp_big_meta.path().join("de")).unwrap();
    std::fs::write(
        tmp_big_meta.path().join("de/core.ftl"),
        "core-preferences = Einstellungen\n",
    )
    .unwrap();
    let big_meta_len = usize::try_from(MAX_LOCALE_META_BYTES).unwrap() + 64;
    let big_meta = format!("native_name = \"{}\"\n", "x".repeat(big_meta_len));
    std::fs::write(tmp_big_meta.path().join("de/locale.toml"), &big_meta).unwrap();

    let err = reg
        .load_locales_from_dir(&owner, tmp_big_meta.path(), false)
        .unwrap_err();
    assert!(
        matches!(err, I18nError::IoError { ref detail, .. } if detail.contains("maximum allowed size")),
        "expected oversized locale.toml rejection, got {err:?}"
    );
    assert_eq!(
        Locale::discover_tags_in_dir(tmp_big_meta.path()),
        vec![("de".to_string(), None)]
    );

    // 3. Symlinked locale directories, .ftl files, and locale.toml files are rejected on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().unwrap();
        let outside_ftl = outside.path().join("secret.ftl");
        std::fs::write(&outside_ftl, "core-preferences = Escaped\n").unwrap();
        let outside_meta = outside.path().join("outside_locale.toml");
        std::fs::write(&outside_meta, "native_name = \"Escaped\"\n").unwrap();
        let outside_dir = outside.path().join("external_de");
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(outside_dir.join("core.ftl"), "core-preferences = Escaped\n").unwrap();

        // 3a. Symlinked <lang>/ directory
        let tmp_sym_dir = tempfile::tempdir().unwrap();
        symlink(&outside_dir, tmp_sym_dir.path().join("de")).unwrap();
        let err = reg
            .load_locales_from_dir(&owner, tmp_sym_dir.path(), false)
            .unwrap_err();
        assert!(
            matches!(err, I18nError::IoError { ref detail, .. } if detail.contains("symlink")),
            "expected symlinked locale dir rejection, got {err:?}"
        );
        assert_eq!(
            Locale::discover_tags_in_dir(tmp_sym_dir.path()),
            Vec::<(String, Option<String>)>::new()
        );

        // 3b. Symlinked .ftl file
        let tmp_sym_ftl = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp_sym_ftl.path().join("de")).unwrap();
        symlink(&outside_ftl, tmp_sym_ftl.path().join("de/core.ftl")).unwrap();
        let err = reg
            .load_locales_from_dir(&owner, tmp_sym_ftl.path(), false)
            .unwrap_err();
        assert!(
            matches!(err, I18nError::IoError { ref detail, .. } if detail.contains("symlink")),
            "expected symlinked .ftl rejection, got {err:?}"
        );
        assert_eq!(
            Locale::discover_tags_in_dir(tmp_sym_ftl.path()),
            Vec::<(String, Option<String>)>::new()
        );

        // 3c. Symlinked locale.toml
        let tmp_sym_meta = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp_sym_meta.path().join("de")).unwrap();
        std::fs::write(
            tmp_sym_meta.path().join("de/core.ftl"),
            "core-preferences = Einstellungen\n",
        )
        .unwrap();
        symlink(&outside_meta, tmp_sym_meta.path().join("de/locale.toml")).unwrap();
        let err = reg
            .load_locales_from_dir(&owner, tmp_sym_meta.path(), false)
            .unwrap_err();
        assert!(
            matches!(err, I18nError::IoError { ref detail, .. } if detail.contains("symlink")),
            "expected symlinked locale.toml rejection, got {err:?}"
        );
        assert_eq!(
            Locale::discover_tags_in_dir(tmp_sym_meta.path()),
            vec![("de".to_string(), None)]
        );
    }
}
