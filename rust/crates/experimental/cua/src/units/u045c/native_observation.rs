//! Host-only decoding of native window observations before tool results reach a caller.

use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::Value;

use super::error::NativeError;
use super::protocol::{NativeState, NativeWindow, parse_native_windows, parse_state_result};

/// Narrow cross-lane facade for the Agent's screenshot/coordinate cache
/// (`coordinates.ts`, owned by unit u045b's `CuaCoordinates`). Implementations keep
/// geometry for every live window and invalidate screenshot mappings on resize.
pub trait NativeWindowCache {
    fn observe(&mut self, app_handle: &str, windows: &[NativeWindow], selected: Option<&str>);
}

/// Public observation with private cache-only records removed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ObservedWindows {
    Windows(Vec<NativeWindow>),
    State(Box<NativeState>),
}

fn strip_cache_only(windows: &[NativeWindow], selected: Option<&str>) -> Vec<NativeWindow> {
    windows
        .iter()
        .filter(|window| !window.cache_only || Some(window.window_id.as_str()) == selected)
        .map(|window| {
            let mut public = window.clone();
            public.cache_only = false;
            public
        })
        .collect()
}

/// Keep geometry for every live window but return only discovered or explicitly
/// selected windows.
/// @param method - `listWindows` or `getState`.
/// @param app_handle / `window_id` - authorized observation identity.
/// @param result - untrusted native reply, including any cache-only records.
/// @param coordinates - the calling Agent's screenshot and coordinate cache.
pub fn observe_native_windows(
    method: &str,
    app_handle: &str,
    window_id: Option<&str>,
    result: &Value,
    coordinates: &mut dyn NativeWindowCache,
) -> Result<ObservedWindows, NativeError> {
    if method == "listWindows" {
        let windows = parse_native_windows(result, true)
            .map_err(|error| NativeError::new("NATIVE_PROTOCOL", error.to_string()))?;
        coordinates.observe(app_handle, &windows, None);
        return Ok(ObservedWindows::Windows(strip_cache_only(&windows, None)));
    }
    let state = parse_state_result(result, true)
        .map_err(|error| NativeError::new("NATIVE_PROTOCOL", error.to_string()))?;
    if state.app_handle != app_handle || state.window_id.as_deref() != window_id {
        return Err(NativeError::new(
            "NATIVE_PROTOCOL",
            "Native observation belongs to another application or window",
        ));
    }
    coordinates.observe(app_handle, &state.windows, window_id);
    let mut public = state;
    public.windows = strip_cache_only(&public.windows, window_id);
    Ok(ObservedWindows::State(Box::new(public)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Cache {
        observed: Vec<(String, usize)>,
    }
    impl NativeWindowCache for Cache {
        fn observe(&mut self, app_handle: &str, windows: &[NativeWindow], _selected: Option<&str>) {
            self.observed.push((app_handle.to_owned(), windows.len()));
        }
    }

    fn window(id: &str, cache_only: bool) -> Value {
        let mut value = json!({
            "windowId": id, "appName": "A", "title": "t",
            "bounds": {"x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0},
            "isOnScreen": true, "onCurrentSpace": null
        });
        if cache_only {
            value["cacheOnly"] = json!(true);
        }
        value
    }

    #[test]
    fn cache_only_windows_are_hidden_except_selected() {
        let result = json!({
            "appHandle": "h", "windowId": "w2", "snapshotId": "s", "tree": "",
            "windows": [window("w1", true), window("w2", true), window("w3", false)],
            "truncated": false
        });
        let mut cache = Cache { observed: vec![] };
        let observed =
            observe_native_windows("getState", "h", Some("w2"), &result, &mut cache).unwrap();
        let ObservedWindows::State(state) = observed else {
            panic!("expected state")
        };
        // Geometry reaches the cache for all three windows; the caller sees w2 + w3.
        assert_eq!(cache.observed[0].1, 3);
        let ids: Vec<&str> = state.windows.iter().map(|w| w.window_id.as_str()).collect();
        assert_eq!(ids, vec!["w2", "w3"]);
    }

    #[test]
    fn foreign_state_rejects() {
        let result = json!({
            "appHandle": "other", "windowId": null, "snapshotId": "s", "tree": "",
            "windows": [], "truncated": false
        });
        let mut cache = Cache { observed: vec![] };
        let error = observe_native_windows("getState", "h", None, &result, &mut cache).unwrap_err();
        assert_eq!(error.code, "NATIVE_PROTOCOL");
        assert_eq!(
            error.message,
            "Native observation belongs to another application or window"
        );
    }
}
