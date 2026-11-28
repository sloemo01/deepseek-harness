//! Native hook-chain execution at the serialized JSON boundary.
//!
//! This is the Rust execution substrate used by the registry-backed test kit.
//! It implements the observable chain ordering, matcher evaluation at each
//! depth, one beneath-run per hook, timeout classification, null-as-an-answer,
//! skip-on-failure, and `.catch` recovery semantics. Host `$` calls are a
//! separate facade supplied by integration.

use std::sync::Arc;
use std::time::Duration;

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio;

use super::matcher::matcher_matches;
use super::module::{HookError, HookNext, RegisteredHook};

pub type CoreCallback =
    Arc<dyn Fn(Value) -> BoxFuture<'static, Result<Value, HookError>> + Send + Sync>;

/// Thrown when a hook asks for a rewrite this host does not serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewriteRefusedError(pub String);

/// Optional input validation before anything beneath runs.
pub type ValidateNext = Arc<dyn Fn(&Value, &RegisteredHook) -> Result<(), String> + Send + Sync>;

fn is_object_or_null(value: &Value) -> bool {
    matches!(value, Value::Null | Value::Array(_) | Value::Object(_))
}

fn failure_line(error: &HookError) -> String {
    match error {
        HookError::Timeout(message) => format!("timeout, {message}"),
        HookError::NoResult => "returned no result".into(),
        HookError::Throw(message) => {
            if message == "returned no result"
                || message.contains("rewrite")
                || message.contains("rerouted")
            {
                message.clone()
            } else {
                format!("threw {message}")
            }
        }
    }
}

/// Run one event through its selected hooks and the engine behavior beneath.
///
/// `hooks` must already be outermost-first, as `HookRegistry::select` returns.
pub async fn dispatch(
    event: &str,
    input: Value,
    hooks: Vec<RegisteredHook>,
    budget: Duration,
    core: CoreCallback,
    validate_next: Option<ValidateNext>,
    report: impl Fn(&str) + Send + Sync + 'static,
) -> Result<Value, HookError> {
    let report = Arc::new(report);

    fn run_from(
        event: String,
        index: usize,
        input: Value,
        hooks: Vec<RegisteredHook>,
        budget: Duration,
        core: CoreCallback,
        validate_next: Option<ValidateNext>,
        report: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> BoxFuture<'static, Result<Value, HookError>> {
        async move {
            for position in index..hooks.len() {
                let hook = hooks[position].clone();
                if hook
                    .matcher
                    .as_ref()
                    .is_some_and(|matcher| !matcher_matches(matcher, &input))
                {
                    continue;
                }
                return run_hook(
                    event,
                    hook,
                    position,
                    input,
                    hooks,
                    budget,
                    core,
                    validate_next,
                    report,
                )
                .await;
            }
            core(input).await
        }
        .boxed()
    }

    #[allow(clippy::too_many_arguments)]
    fn run_hook(
        event: String,
        hook: RegisteredHook,
        index: usize,
        input: Value,
        hooks: Vec<RegisteredHook>,
        budget: Duration,
        core: CoreCallback,
        validate_next: Option<ValidateNext>,
        report: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> BoxFuture<'static, Result<Value, HookError>> {
        async move {
            let beneath_state = Arc::new(tokio::sync::Mutex::new(
                None::<
                    dsh_prelude::futures::future::Shared<
                        BoxFuture<'static, Result<Value, HookError>>,
                    >,
                >,
            ));
            let next_hooks = hooks.clone();
            let next_core = core.clone();
            let next_validate = validate_next.clone();
            let next_report = report.clone();
            let next_event = event.clone();
            let next_hook = hook.clone();
            let next_beneath_state = beneath_state.clone();
            let next = HookNext::new(Arc::new(move |next_input| {
                if let Some(validate) = &next_validate {
                    if let Err(error) = validate(&next_input, &next_hook) {
                        return async move { Err(HookError::Throw(error)) }.boxed();
                    }
                }
                let beneath = run_from(
                    next_event.clone(),
                    index + 1,
                    next_input,
                    next_hooks.clone(),
                    budget,
                    next_core.clone(),
                    next_validate.clone(),
                    next_report.clone(),
                )
                .shared();
                if let Ok(mut state) = next_beneath_state.try_lock() {
                    *state = Some(beneath.clone());
                }
                beneath.boxed()
            }));

            let call = (hook.hook)(input.clone(), next);
            let result = match tokio::time::timeout(budget, call).await {
                Ok(result) => result,
                Err(_) => Err(HookError::Timeout(format!(
                    "ran past its {} ms limit",
                    budget.as_millis()
                ))),
            };

            match result {
                Ok(value) if is_object_or_null(&value) => {
                    // Whatever the hook started beneath still runs to its end
                    // before the event settles.
                    let beneath = beneath_state.lock().await.clone();
                    if let Some(beneath) = beneath {
                        let _ = beneath.await;
                    }
                    Ok(value)
                }
                Ok(_) => Err(HookError::NoResult),
                Err(error) => {
                    let line = failure_line(&error);
                    {
                        let mut reported =
                            hook.reported.lock().expect("hook reported state poisoned");
                        if reported.insert(error.failure_kind().into()) {
                            report(&format!(
                                "{}: {} hook skipped: {}",
                                hook.mod_.name, event, line
                            ));
                        }
                    }

                    let catch_handler = {
                        hook.catch_handler
                            .lock()
                            .expect("hook catch state poisoned")
                            .clone()
                    };
                    if let Some(catch) = catch_handler {
                        // The handler shares beneath-run identity through the
                        // same `next` state shape; this boundary exposes no
                        // mutable JavaScript Promise, so a fresh next closure
                        // rejects a second run in the same way.
                        let catch_hooks = hooks.clone();
                        let catch_core = core.clone();
                        let catch_validate = validate_next.clone();
                        let catch_report = report.clone();
                        let catch_event = event.clone();
                        let catch_next = HookNext::new(Arc::new(move |next_input| {
                            if let Some(validate) = &catch_validate {
                                if let Err(error) = validate(&next_input, &hook) {
                                    return async move { Err(HookError::Throw(error)) }.boxed();
                                }
                            }
                            run_from(
                                catch_event.clone(),
                                index + 1,
                                next_input,
                                catch_hooks.clone(),
                                Duration::from_millis(1_000),
                                catch_core.clone(),
                                catch_validate.clone(),
                                catch_report.clone(),
                            )
                        }));
                        if let Ok(Ok(value)) = tokio::time::timeout(
                            Duration::from_millis(1_000),
                            catch(input.clone(), catch_next),
                        )
                        .await
                        {
                            if is_object_or_null(&value) {
                                return Ok(value);
                            }
                        }
                    }

                    // A failed hook is skipped: if it already ran beneath that
                    // result stands, otherwise the chain continues beneath it.
                    let beneath = beneath_state.lock().await.clone();
                    if let Some(beneath) = beneath {
                        beneath.await
                    } else {
                        run_from(
                            event,
                            index + 1,
                            input,
                            hooks,
                            budget,
                            core,
                            validate_next,
                            report,
                        )
                        .await
                    }
                }
            }
        }
        .boxed()
    }

    run_from(
        event.into(),
        0,
        input,
        hooks,
        budget,
        core,
        validate_next,
        report,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    use crate::units::u063c::module::LoadedMod;

    fn hook(event: &str, callback: crate::units::u063c::module::HookCallback) -> RegisteredHook {
        RegisteredHook {
            mod_: LoadedMod {
                name: "m".into(),
                version: None,
                root: "/".into(),
                options: Default::default(),
                order: 0,
            },
            event: event.into(),
            matcher: None,
            hook: callback,
            catch_handler: Default::default(),
            reported: Default::default(),
        }
    }

    #[tokio::test]
    async fn rewrite_reaches_core_once() {
        let callback: crate::units::u063c::module::HookCallback =
            Arc::new(|_input, next| async move { next.call(json!("rewritten")).await }.boxed());
        let core: CoreCallback =
            Arc::new(|input| async move { Ok(json!({"core": input})) }.boxed());
        let result = dispatch(
            "x",
            json!("original"),
            vec![hook("*", callback)],
            Duration::from_secs(1),
            core,
            None,
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(result, json!({"core":"rewritten"}));
    }
}
