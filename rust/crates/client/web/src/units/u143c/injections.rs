//! Page-side interpreter for the structured index injection table.
//!
//! Rows are JSON data shared with the Host webserver. The interpreter preserves
//! the source contract's strict table ordering while keeping browser effects behind
//! a sink so the native shell can consume boot globals without embedding a script
//! engine or WebView.

use std::future::Future;

use dsh_ui_prelude::{
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Document region a rendered row targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde", rename_all = "lowercase")]
pub enum IndexInjectionPlacement {
    Head,
    Body,
}

/// One structured index injection row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    crate = "dsh_ui_prelude::serde",
    tag = "kind",
    rename_all = "kebab-case"
)]
pub enum IndexInjection {
    /// Assign a JSON-serializable value to a global property before later script rows.
    Global { name: String, value: Value },
    /// Inline classic script text.
    Script {
        placement: IndexInjectionPlacement,
        text: String,
    },
    /// External classic script, awaited in table order.
    ScriptSrc {
        placement: IndexInjectionPlacement,
        src: String,
    },
    /// Advisory preload; interpreters that cannot preload without executing ignore it.
    ScriptPreload { src: String },
    /// Inline style text installed in the head.
    Style { text: String },
    /// Raw markup fragment.
    Html {
        placement: IndexInjectionPlacement,
        html: String,
    },
}

/// Effects the browser interpreter would perform for non-external rows.
///
/// Native integrations decide which effects are meaningful. In particular, Rust
/// product UI must not execute `Script` rows; a bootstrap adapter may surface them
/// as unsupported or translate their already-known data before calling this sink.
pub trait IndexInjectionSink {
    fn global(&mut self, name: &str, value: &Value);
    fn script(&mut self, placement: IndexInjectionPlacement, text: &str);
    fn style(&mut self, text: &str);
    fn html(&mut self, placement: IndexInjectionPlacement, html: &str);
}

/// Execute every row in table order.
///
/// `load_script` owns the transport and execution of one external script row. Its
/// error aborts the table immediately, as a rejected script load does in the source.
pub async fn apply_index_injections<S, L, Fut, E>(
    rows: &[IndexInjection],
    sink: &mut S,
    mut load_script: L,
) -> Result<(), E>
where
    S: IndexInjectionSink + ?Sized,
    L: FnMut(String) -> Fut,
    Fut: Future<Output = Result<(), E>>,
{
    for row in rows {
        match row {
            IndexInjection::Global { name, value } => sink.global(name, value),
            IndexInjection::Script { placement, text } => sink.script(*placement, text),
            IndexInjection::ScriptSrc { src, .. } => load_script(src.clone()).await?,
            IndexInjection::ScriptPreload { .. } => {}
            IndexInjection::Style { text } => sink.style(text),
            IndexInjection::Html { placement, html } => sink.html(*placement, html),
        }
    }
    Ok(())
}

/// One recorded effect, useful for static deployments and behavior tests.
#[derive(Clone, Debug, PartialEq)]
pub enum InjectionEffect {
    Global(String, Value),
    Script(IndexInjectionPlacement, String),
    Style(String),
    Html(IndexInjectionPlacement, String),
}

/// Injection sink that records effects in execution order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordingInjectionSink {
    pub effects: Vec<InjectionEffect>,
}

impl IndexInjectionSink for RecordingInjectionSink {
    fn global(&mut self, name: &str, value: &Value) {
        self.effects
            .push(InjectionEffect::Global(name.to_owned(), value.clone()));
    }

    fn script(&mut self, placement: IndexInjectionPlacement, text: &str) {
        self.effects
            .push(InjectionEffect::Script(placement, text.to_owned()));
    }

    fn style(&mut self, text: &str) {
        self.effects.push(InjectionEffect::Style(text.to_owned()));
    }

    fn html(&mut self, placement: IndexInjectionPlacement, html: &str) {
        self.effects
            .push(InjectionEffect::Html(placement, html.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn rows_use_the_host_wire_representation() {
        let row: IndexInjection = dsh_ui_prelude::serde_json::from_value(json!({
            "kind": "script-src",
            "placement": "body",
            "src": "plugins/example/client.js"
        }))
        .unwrap();
        assert_eq!(
            row,
            IndexInjection::ScriptSrc {
                placement: IndexInjectionPlacement::Body,
                src: "plugins/example/client.js".into(),
            }
        );
        assert_eq!(
            dsh_ui_prelude::serde_json::to_value(&IndexInjection::ScriptPreload {
                src: "/boot.js".into()
            })
            .unwrap(),
            json!({"kind":"script-preload","src":"/boot.js"})
        );
    }

    #[test]
    fn interpreter_executes_rows_strictly_in_table_order() {
        let rows = [
            IndexInjection::Global {
                name: "__first".into(),
                value: json!(1),
            },
            IndexInjection::ScriptSrc {
                placement: IndexInjectionPlacement::Head,
                src: "/one.js".into(),
            },
            IndexInjection::ScriptPreload {
                src: "/ignored.js".into(),
            },
            IndexInjection::Style {
                text: "html{}".into(),
            },
            IndexInjection::Html {
                placement: IndexInjectionPlacement::Body,
                html: "<main></main>".into(),
            },
        ];
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut sink = RecordingInjectionSink::default();
            let mut loaded = Vec::new();
            apply_index_injections(&rows, &mut sink, |src| {
                loaded.push(src);
                std::future::ready(Ok::<(), String>(()))
            })
            .await
            .unwrap();
            assert_eq!(loaded, ["/one.js"]);
            assert_eq!(
                sink.effects,
                [
                    InjectionEffect::Global("__first".into(), json!(1)),
                    InjectionEffect::Style("html{}".into()),
                    InjectionEffect::Html(IndexInjectionPlacement::Body, "<main></main>".into()),
                ]
            );
        });
    }

    #[test]
    fn an_external_script_error_stops_the_table() {
        let rows = [
            IndexInjection::ScriptSrc {
                placement: IndexInjectionPlacement::Body,
                src: "/broken.js".into(),
            },
            IndexInjection::Style {
                text: "late".into(),
            },
        ];
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut sink = RecordingInjectionSink::default();
            let result = apply_index_injections(&rows, &mut sink, |_| {
                std::future::ready(Err::<(), _>("script failed".to_owned()))
            })
            .await;
            assert_eq!(result, Err("script failed".to_owned()));
            assert!(sink.effects.is_empty());
        });
    }
}
