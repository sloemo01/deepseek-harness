use std::collections::HashMap;

use dsh_prelude::serde_json::{Map, Value};

use crate::units::u045b::{CuaAppHandle, CuaWindowInfo};

/// Native-error facade used by coordinate conversion. The `code` values are part
/// of the externally visible tool/protocol behavior.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuaNativeError {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for CuaNativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for CuaNativeError {}

fn native_error(code: &'static str, message: &str) -> CuaNativeError {
    CuaNativeError {
        code,
        message: message.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    width: f64,
    height: f64,
    image: Option<(f64, f64)>,
}

/// Tracks only the current window geometry and last successfully prepared screenshot.
#[derive(Default)]
pub struct CuaCoordinates {
    applications: HashMap<CuaAppHandle, HashMap<String, Frame>>,
}

impl CuaCoordinates {
    pub fn new() -> Self {
        Self::default()
    }

    /// Invalidate screenshot mappings when a window closes or changes size.
    pub fn observe(
        &mut self,
        app_handle: &str,
        windows: &[CuaWindowInfo],
        window_id: Option<&str>,
    ) {
        let previous = self.applications.get(app_handle);
        let mut current: HashMap<String, Frame> = match window_id {
            None => HashMap::new(),
            Some(_) => previous.cloned().unwrap_or_default(),
        };
        if let Some(selected) = window_id {
            if !windows.iter().any(|window| window.window_id == selected) {
                current.remove(selected);
            }
        }
        for window in windows {
            let width = window.bounds.width;
            let height = window.bounds.height;
            let old = previous.and_then(|frames| frames.get(&window.window_id));
            let frame = match old {
                Some(old) if old.width == width && old.height == height => *old,
                _ => Frame {
                    width,
                    height,
                    image: None,
                },
            };
            current.insert(window.window_id.clone(), frame);
        }
        self.applications.insert(app_handle.to_owned(), current);
    }

    /// Bind the exact image delivered to the model to its native window size.
    pub fn screenshot(
        &mut self,
        app_handle: &str,
        window_id: &str,
        bounds: (f64, f64),
        image: (u32, u32),
    ) {
        self.applications
            .entry(app_handle.to_owned())
            .or_default()
            .insert(
                window_id.to_owned(),
                Frame {
                    width: bounds.0,
                    height: bounds.1,
                    image: Some((image.0 as f64, image.1 as f64)),
                },
            );
    }

    /// Convert admitted coordinate arguments once, before native dispatch.
    /// `params` is the operation's JSON object; the returned object has `relative`
    /// removed and all coordinate fields scaled into native window units.
    pub fn parameters(
        &self,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, CuaNativeError> {
        let mut native = params.clone();
        let has_point = params.contains_key("x");
        let has_drag = params.contains_key("fromX");
        if !has_point && !has_drag {
            return Ok(native);
        }
        let app = params
            .get("appHandle")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let window = params
            .get("windowId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let frame = self
            .applications
            .get(app)
            .and_then(|frames| frames.get(window))
            .copied()
            .filter(|frame| frame.width > 0.0 && frame.height > 0.0)
            .ok_or_else(|| {
                native_error(
                    "STALE_SNAPSHOT",
                    "Read fresh window state before coordinate input",
                )
            })?;
        let relative = params.get("relative") == Some(&Value::Bool(true));
        if !relative && frame.image.is_none() {
            return Err(native_error(
                "SCREENSHOT_REQUIRED",
                "Take a fresh screenshot before using absolute pixel coordinates",
            ));
        }
        let convert = |value: f64, axis_width: bool| -> Result<f64, CuaNativeError> {
            let frame_axis = if axis_width {
                frame.width
            } else {
                frame.height
            };
            let pixels = frame
                .image
                .map(|image| if axis_width { image.0 } else { image.1 })
                .unwrap_or(frame_axis);
            if relative {
                Ok((value / 1000.0 * frame_axis).min((frame_axis - 1.0).max(0.0)))
            } else {
                if value >= pixels {
                    return Err(native_error(
                        "INVALID_ARGUMENT",
                        "Coordinate is outside the latest screenshot",
                    ));
                }
                Ok(value * frame_axis / pixels)
            }
        };
        native.remove("relative");
        if has_point {
            let x = params.get("x").and_then(Value::as_f64).unwrap_or(0.0);
            let y = params.get("y").and_then(Value::as_f64).unwrap_or(0.0);
            native.insert("x".into(), Value::from(convert(x, true)?));
            native.insert("y".into(), Value::from(convert(y, false)?));
        } else {
            for (key, width) in [
                ("fromX", true),
                ("fromY", false),
                ("toX", true),
                ("toY", false),
            ] {
                let value = params.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                native.insert(key.into(), Value::from(convert(value, width)?));
            }
        }
        Ok(native)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u045b::CuaBounds;

    fn window(width: f64, height: f64) -> CuaWindowInfo {
        CuaWindowInfo {
            window_id: "w".into(),
            title: None,
            bounds: CuaBounds {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            focused: None,
            minimized: None,
            space: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn resize_invalidates_screenshot_mapping() {
        let mut c = CuaCoordinates::new();
        c.observe("a", &[window(100.0, 100.0)], None);
        c.screenshot("a", "w", (100.0, 100.0), (50, 50));
        c.observe("a", &[window(200.0, 100.0)], None);
        let mut p = Map::new();
        p.insert("appHandle".into(), "a".into());
        p.insert("windowId".into(), "w".into());
        p.insert("x".into(), 10.into());
        p.insert("y".into(), 10.into());
        assert_eq!(c.parameters(&p).unwrap_err().code, "SCREENSHOT_REQUIRED");
    }
}
