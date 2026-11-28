//! Migration unit `u079b`: the shared subprocess harness and direct-agent fixture-turn
//! driver of `packages/test-support/loader-smoke` (`index.ts` and `agent-turn.ts`).

pub mod agent_turn;
pub mod launch;

pub use agent_turn::*;
pub use launch::*;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::TokenUsage;
    use dsh_prelude::serde_json::json;

    #[test]
    fn resolve_example_mode_defaults_to_src() {
        assert_eq!(resolve_example_mode(None).unwrap(), ExampleMode::Src);
        assert_eq!(resolve_example_mode(Some("")).unwrap(), ExampleMode::Src);
        assert_eq!(resolve_example_mode(Some("src")).unwrap(), ExampleMode::Src);
        assert_eq!(resolve_example_mode(Some("lib")).unwrap(), ExampleMode::Lib);
    }

    #[test]
    fn resolve_example_mode_rejects_unknown_values() {
        let err = resolve_example_mode(Some("Lib")).unwrap_err();
        assert_eq!(
            err.to_string(),
            "DSH_EXAMPLE_MODE must be 'src' or 'lib', got \"Lib\"."
        );
    }

    #[test]
    fn to_lib_bin_rewrites_src_segment() {
        assert_eq!(
            to_lib_bin("/repo/packages/foo/src/bin.ts").unwrap(),
            "/repo/packages/foo/lib/bin.js"
        );
        assert_eq!(
            to_lib_bin("C:\\repo\\pkg\\src\\bin.ts").unwrap(),
            "C:\\repo\\pkg\\lib\\bin.js"
        );
        // A `.ts` suffix is only rewritten at the very end.
        assert_eq!(
            to_lib_bin("/repo/pkg/src/bin.ts.bak").unwrap(),
            "/repo/pkg/lib/bin.ts.bak"
        );
    }

    #[test]
    fn to_lib_bin_rejects_paths_without_src_segment() {
        let err = to_lib_bin("/repo/packages/foo/lib/bin.js").unwrap_err();
        assert_eq!(
            err.to_string(),
            "resolveExampleLaunch: expected a \"/src/\" segment or Windows equivalent in bin path \"/repo/packages/foo/lib/bin.js\"."
        );
    }

    #[test]
    fn lib_mode_launch_uses_plain_node() {
        let launch = resolve_example_launch(&ExampleLaunchOptions {
            src_bin: "/repo/pkg/src/bin.ts".to_owned(),
            mode: Some(ExampleMode::Lib),
            config_args: Some(vec!["config.yml".to_owned()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(launch.args, vec!["/repo/pkg/lib/bin.js", "config.yml"]);
        assert!(launch.env.contains_key("http_proxy"));
        assert_eq!(launch.env.get("http_proxy"), Some(&None));
        assert!(!launch.env.contains_key("TSX_TSCONFIG_PATH"));
    }

    #[test]
    fn lib_mode_launch_prefers_explicit_lib_bin() {
        let launch = resolve_example_launch(&ExampleLaunchOptions {
            src_bin: "fixtures/bin.ts".to_owned(),
            lib_bin: Some("fixtures/bin-node.ts".to_owned()),
            mode: Some(ExampleMode::Lib),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(launch.args, vec!["fixtures/bin-node.ts"]);
    }

    #[test]
    fn src_mode_requires_tsconfig() {
        let err = resolve_example_launch(&ExampleLaunchOptions {
            src_bin: "/repo/pkg/src/bin.ts".to_owned(),
            mode: Some(ExampleMode::Src),
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "resolveExampleLaunch: 'src' mode needs tsconfigPath for the workspace paths map."
        );
    }

    #[test]
    fn src_mode_launch_adds_import_flag_and_tsconfig_env() {
        let launch = resolve_example_launch(&ExampleLaunchOptions {
            src_bin: "/repo/pkg/src/bin.ts".to_owned(),
            mode: Some(ExampleMode::Src),
            tsconfig_path: Some("/repo/tsconfig.json".to_owned()),
            source_import: Some(SourceImport::TsxEsm),
            tsx_import: Some("file:///repo/node_modules/tsx/dist/esm/index.mjs".to_owned()),
            config_args: Some(vec!["--config".to_owned(), "c.yml".to_owned()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            launch.args,
            vec![
                "--import",
                "file:///repo/node_modules/tsx/dist/esm/index.mjs",
                "/repo/pkg/src/bin.ts",
                "--config",
                "c.yml"
            ]
        );
        assert_eq!(
            launch.env.get("TSX_TSCONFIG_PATH"),
            Some(&Some("/repo/tsconfig.json".to_owned()))
        );
    }

    #[test]
    fn caller_env_layers_over_cleared_proxy() {
        let mut overlay = EnvOverlay::new();
        overlay.insert("http_proxy".to_owned(), Some("http://fixture".to_owned()));
        let launch = resolve_example_launch(&ExampleLaunchOptions {
            src_bin: "/repo/pkg/src/bin.ts".to_owned(),
            mode: Some(ExampleMode::Lib),
            env: Some(overlay),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            launch.env.get("http_proxy"),
            Some(&Some("http://fixture".to_owned()))
        );
        assert_eq!(launch.env.get("ALL_PROXY"), Some(&None));
    }

    fn usage(input: u64, output: u64) -> TokenUsage {
        TokenUsage {
            input_tokens: input,
            output_tokens: output,
            total_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
        }
    }

    #[test]
    fn add_usage_sums_required_counts() {
        let total = add_usage(None, &usage(3, 4));
        assert_eq!(total.input_tokens, 3);
        assert_eq!(total.output_tokens, 4);
        let total = add_usage(Some(&total), &usage(2, 1));
        assert_eq!(total.input_tokens, 5);
        assert_eq!(total.output_tokens, 5);
        assert_eq!(total.cache_read_tokens, None);
    }

    #[test]
    fn add_usage_carries_optional_counts_when_either_side_has_them() {
        let mut step = usage(1, 1);
        step.cache_read_tokens = Some(10);
        let total = add_usage(None, &step);
        assert_eq!(total.cache_read_tokens, Some(10));
        assert_eq!(total.cache_write_tokens, None);
        // Once present, a missing side contributes zero but the key survives.
        let total = add_usage(Some(&total), &usage(1, 1));
        assert_eq!(total.cache_read_tokens, Some(10));
    }

    #[test]
    fn assistant_text_joins_text_blocks_only() {
        let content = json!([
            {"type": "text", "text": "hello"},
            {"type": "reasoning", "text": "hidden"},
            {"type": "text", "text": " world"}
        ]);
        assert_eq!(assistant_text(&content), Some("hello world".to_owned()));
    }

    #[test]
    fn assistant_text_is_none_without_text_blocks() {
        let content = json!([{"type": "reasoning", "text": "hidden"}]);
        assert_eq!(assistant_text(&content), None);
    }
}
