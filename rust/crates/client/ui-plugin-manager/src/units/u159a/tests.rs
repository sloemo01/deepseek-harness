use super::*;

#[test]
fn every_dictionary_is_complete_and_non_empty_where_source_is() {
    assert_eq!(KEY_COUNT, 297);
    assert_eq!(PluginManagerLocaleKey::ALL.len(), KEY_COUNT);
    for (i, key) in PluginManagerLocaleKey::ALL.into_iter().enumerate() {
        assert_eq!(key as usize, i);
        assert_eq!(PluginManagerLocaleKey::from_key(key.as_str()), Some(key));
    }
    assert_eq!(messages().count(), KEY_COUNT * Locale::ALL.len());
}

#[test]
fn preserves_source_copy_verbatim() {
    use PluginManagerLocaleKey as K;
    assert_eq!(NS, "pluginManager");
    assert_eq!(INSTALL_GIT_EXAMPLE, "https://github.com/author/dsh-plugin");
    assert_eq!(INSTALL_PATH_EXAMPLE, "/Users/name/my-plugin");
    assert_eq!(PluginManagerCopy::new(Locale::Zh).t(K::Panel), "插件");
    assert_eq!(
        PluginManagerCopy::new(Locale::Zh).t(K::SettingsEntry),
        "插件管理"
    );
    assert_eq!(
        PluginManagerCopy::new(Locale::Ja).t(K::SettingsEntry),
        "プラグイン管理"
    );
    assert_eq!(
        PluginManagerCopy::new(Locale::En).t(K::InstallGuideIdTitle),
        "Enter the plugin's npm package name"
    );
    assert_eq!(
        PluginManagerCopy::new(Locale::Es).t(K::InstallExistingDescription),
        "Admite paquetes npm, repositorios Git y directorios locales"
    );
}

#[test]
fn interpolates_like_the_web_translate_function() {
    use PluginManagerLocaleKey as K;
    let zh = PluginManagerCopy::new(Locale::Zh);
    assert_eq!(
        zh.t_with(K::PartsCountRunning, &[("count", "3")]),
        "3 运行中"
    );
    assert_eq!(zh.t_with(K::EnableToggle, &[]), "启用 {name}");
    assert_eq!(interpolate("{a}{b}", &[("a", "{b}"), ("b", "x")]), "{b}x");
    assert_eq!(
        interpolate("{ a} {} {a-b} {", &[("a", "x")]),
        "{ a} {} {a-b} {"
    );
    assert_eq!(interpolate("{ä}{a_1}", &[("a_1", "y")]), "{ä}y");
}

#[test]
fn untyped_keys_fall_back_to_common_then_the_key() {
    struct Common;
    impl CommonLookup for Common {
        fn common(&self, chain: &[Locale], key: &str) -> Option<&str> {
            (chain == [Locale::De, Locale::En] && key == "commonOnly").then_some("Abbrechen {x}")
        }
    }
    let de = PluginManagerCopy::new(Locale::De);
    assert_eq!(
        de.t_key("commonOnly", Some(&[("x", "!")]), &Common),
        "Abbrechen !"
    );
    assert_eq!(de.t_key("commonOnly", None, &Common), "Abbrechen {x}");
    assert_eq!(de.t_key("missing", None, &NoCommon), "missing");
    assert_eq!(
        de.t_key("retry", None, &NoCommon),
        de.t(PluginManagerLocaleKey::Retry).to_string()
    );
}
