//! Windows platform guidance and the exact method-detail composition over the shared
//! CUA operation catalog.
//!
//! `COMMON_GUIDANCE` is mirrored verbatim from `@deepseek-ai/dsh-cua/guidance` because the
//! shared catalog transformation must compose over the exact source text; the cua crate
//! lane owns the canonical constant and this copy is the documented cross-lane facade.

/// Windows operation levels, application selectors, and input availability.
pub const PLATFORM_GUIDANCE: &str = "Windows: accessibility tree operations are available only at window level. Simulated mouse and keyboard input are available at window level. Supported modifiers: ctrl, alt, shift, win. control is an alias for ctrl. Key and mouse holds use desktop input. Keep the target in front while holding inputs. Release through the same window. After focus changes, an up releases desktop input without restoring focus; the original window may not receive that event.";

/// Shared model instructions for the native application and window operation catalog.
///
/// Facade copy of the cua lane text; keep byte-identical with `@deepseek-ai/dsh-cua/guidance`.
pub const COMMON_GUIDANCE: &str = r#"Use cua to observe and operate native applications. Always use cua.getCapabilities() to confirm whether a specific API is available on the current platform; its reported capabilities take precedence over availability statements in these instructions. All methods are async. Actions report dispatch evidence, not verified completion. If sessionLocked is true or an operation reports SESSION_LOCKED, stop UI actions and ask the user to unlock the desktop session; null or unknown means verify a usable unlocked desktop session first. cua.getApp requests user consent; if access is denied or revoked, stop using that application until the user explicitly permits another request, and never bypass a refusal or switch tools to avoid it. Never replay uncertain input without a fresh observation.

Call inspect(...values) to display selected observation results.

Signatures show resolved return values after await. ActionResult = { dispatched: boolean, foregroundChanged?: boolean | null }; foregroundChanged is omitted when not sampled and null when the sample is unavailable. JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue }; numbers must be finite. App is the application object with readonly app.appHandle: string (opaque) and the methods listed below for app level. Window is the window object with readonly window.windowId: string and the methods listed below for window level. Window IDs are opaque provider-issued strings; preserve them verbatim.

Supported modifier names depend on the platform and the operation; see the platform guidance.

Setup and discovery:
- cua.getCapabilities() -> { platform: string, permissions: { accessibility: boolean, screenRecording: boolean }, appLevelAccessibility: boolean, systemInput: boolean, keyboard: ('app' | 'window')[], sessionLocked: boolean | null, methods: string[], coordinateSpace: 'screenshot-pixels', browser: false } — inspect reported permissions, sessionLocked, methods, and keyboard scopes without requesting permissions.
- cua.listApps() -> { id: string, displayName: string, isRunning: boolean, pid?: number }[] — list applications the provider exposes for selection with their current running state; pass the returned id unchanged to cua.getApp.
- cua.findApps(query: string) -> { id: string, displayName: string, path: string, isRunning: boolean, pid?: number }[] — search installed applications, including stopped matches.
- cua.getState() -> { apps: { id: string, displayName: string, isRunning: boolean, pid?: number }[], browsers: [] } — summarize the same provider discovery; this is not an accessibility observation.
- cua.getApp(selector: string) -> App — select an application by provider-issued discovery ID, name, bundle ID, or absolute path where supported, obtain consent, start a stopped application in the background only where the provider supports launch, and return without reading accessibility state or activating the app.
- app.getWindows() -> { windowId: string, appName: string, title: string, bounds: { x: number, y: number, width: number, height: number }, isOnScreen: boolean, onCurrentSpace: boolean | null }[] — enumerate windows with global native bounds; null onCurrentSpace means unknown Space membership.
- app.getWindow(windowId: string) -> Window — select a window by an ID from getWindows without reading accessibility state. Providers reject closed or foreign windows when operating on them.
- app.activate() -> ActionResult — request explicit foreground activation; use only when foreground access is required.
- app.show() -> { dispatched: boolean, windowId: string | null, foregroundChanged: boolean | null } — unhide the app and restore its selected, focused, main, or sole window without activation.
- window.show() -> { dispatched: boolean, windowId: string | null, foregroundChanged: boolean | null } — unhide and restore that explicit window without activation.

## Accessibility tree
Available at app or window level depending on the platform.

Read getAccessibilityTree explicitly before using element ids. Selection and screenshots do not read or replace the current accessibility snapshot. Element ids are opaque strings from the latest successful tree; the object facade keeps one current snapshot per app across its repeated app and window objects, a new read replaces it, and a failed read invalidates the previous one. Repeated strings can appear for different elements, so do not reuse an old id blindly, and element operations do not fall back to pointer input or typing.
- getAccessibilityTree(options?: { includeMenus?: boolean, details?: boolean, maxElements?: number, maxDepth?: number }) -> string — set the node count or depth for one read. Omitted limits use the provider settings. includeMenus expands menu contents and details adds identifiers, native bounds, and complete action names.
- listActions(elementId: string) -> string[] — list the actions an element advertises.
- getActionSchema(action: string) -> JSON Schema — query the parameter schema for an action.
- invoke(elementId: string) -> ActionResult — invoke the element's default action; dispatched is false when it has none.
- performAction(elementId: string, action: string, argument?: JsonValue) -> ActionResult — perform an observed action with an optional direct JSON argument.
- setValue(elementId: string, value: JsonValue) -> ActionResult — write a control value.
- selectText(elementId: string, text: string, options?: { prefix?: string, suffix?: string, selectionType?: 'text' | 'cursor_before' | 'cursor_after' }) -> ActionResult — select one literal occurrence or place the cursor beside it, using adjacent context to disambiguate.

## Screenshots
Use an explicit window for screenshots.
- getScreenshot() -> Image — capture the selected window as a stored image with readonly attachmentId, path, width, and height. Pass selected screenshots to inspect(...values) to display them; read the window ID from window.windowId.

## Simulated mouse
Use an explicit window for pointer input. Before coordinate input, including relative coordinates, obtain a successful getAccessibilityTree observation covering that window or take its screenshot. Absolute pixel coordinates require a returned screenshot.
- mouseMove(target: string | [number, number], options?: { relative?: boolean }) -> { dispatched: boolean, foregroundChanged?: boolean | null, hoverRoute: 'accessibility' | 'system-pointer', systemPointerMoved: boolean } — request a mouse move to the target without pressing a button; inspect hoverRoute and systemPointerMoved, and expect no automatic pointer restoration.
- toggleMouse(mouseButton: 'left' | 'right' | 'middle', direction: 'down' | 'up') -> ActionResult — press or release the specified mouse button at the current pointer position without moving it. No coordinates are accepted. Send 'up' to release a held button immediately.
- click(target: string | [number, number], options?: { mouseButton?: 'left' | 'right' | 'middle', clickCount?: 1 | 2, modifiers?: Modifier[], holdMs?: number, relative?: boolean }) -> ActionResult — click an element id or point, or perform a left-button double-click; holdMs controls the press duration of each press.
- scroll(options: { x: number, y: number, deltaLinesX: number, deltaLinesY: number, relative?: boolean }) -> ActionResult — scroll at a point; deltas are integers from -10 to 10 with at least one nonzero, and positive values reveal content above or left.
- drag(from: [number, number], to: [number, number], options?: { mouseButton?: 'left' | 'right' | 'middle', modifiers?: Modifier[], relative?: boolean }) -> ActionResult — drag between two points of one window.

A string target is an element id; coordinate targets are [x, y] and are pixels in the latest returned screenshot by default. With relative: true they are integer thousandths of the window width and height from 0 to 999, based on the current accessibility observation or screenshot. Left clicks support one or two presses; right and middle clicks support one. FOREGROUND_REQUIRED means explain the need, then explicitly activate the target and observe again; activation is never automatic. Read fresh state after actions, and treat WINDOW_CHANGED, STALE_SNAPSHOT, and SCREENSHOT_REQUIRED as requiring the stated fresh observation or capture before any retry.

## Simulated keyboard
Available at app or window level depending on the platform.
- typeText(text: string) -> ActionResult — type literal text at the app's current focus; line endings send Return and tabs send Tab.
- paste(text: string, options?: { format?: 'text' | 'html' }) -> ActionResult — deliver text or HTML through the app's Paste command, restoring prior clipboard contents unless another writer changes them; a Paste failure is surfaced without substituting typeText, and PASTE_NOT_CONSUMED means inspect before any retry.
- pressKey(key: string, modifiers?: Modifier[]) -> ActionResult — press and release one complete keystroke. For example pressKey('Tab', ['shift']) or pressKey('+'). Key names are platform-defined strings. Pass key and modifiers separately; do not pack them into a chord string.
- sendKeyEvent(key: string, direction: 'down' | 'up') -> ActionResult — send one key-down or key-up event; key accepts a single key name, including a modifier.

click, drag, and pressKey are convenience operations; sendKeyEvent, mouseMove, and toggleMouse are primitive operations. For complex action combinations, decompose convenience operations into sequences of primitive operations supported by the current platform."#;

/// Per-method Windows detail appended to or replacing catalog entries, keyed exactly as
/// the TypeScript `methodDetails` map.
fn method_detail(method: &str) -> Option<&'static str> {
    match method {
        "cua.getApp" => Some(
            "Windows accepts an exact AUMID returned by listApps or an existing absolute .exe path, including an executable absent from listApps. Display names and PIDs are not alternative selectors. Selection uses the existing application consent flow and starts the application only when it is not running.",
        ),
        "cua.findApps" => Some(
            "Not implemented on Windows. Use listApps to discover applications, or pass a known absolute .exe path to getApp.",
        ),
        "getAccessibilityTree" => Some(
            "Set the node count or depth for one read. Windows accepts maxElements from 1 to 10000 and maxDepth from 1 to 100. Omitted limits use the provider settings; maxDepth=1 includes only the window root. If the tree is truncated, select a narrower window or increase the relevant limit. includeMenus expands menu contents. Element IDs are UI Automation RuntimeIds formatted as slash-separated integer strings, such as \"12/345/6\". Pass the complete string unchanged as elementId. Each element lists all its supported patterns, not action names. Disabled is an observed state, not a prohibition on attempting an operation.",
        ),
        "listActions" => Some(
            "Actions use case-sensitive Pattern.Action names, such as \"Invoke.Invoke\", \"Toggle.Toggle\", and \"ExpandCollapse.Expand\". Each pattern has a known set of native UI Automation operations. One pattern can expose multiple actions. Use a known operation of an advertised pattern directly; call listActions when you need to confirm the exposed operations. Query methods are not exposed through performAction.",
        ),
        "invoke" => Some(
            "The provider chooses default action for well-known patterns. A failed operation is not retried through another pattern or simulated input.",
        ),
        "paste" => Some(
            "Write text or HTML to the system clipboard and send Ctrl+V to the target window. The new clipboard contents remain in place. Return dispatch evidence, not confirmation that the target applied the content; observe the target before continuing. A failure is reported without substituting typeText.",
        ),
        "performAction" => Some(
            "Use the exact Pattern.Action name. Omit argument or pass null for a parameter-free operation. Pass a single parameter as its direct JSON value; pass multiple parameters as an object using their native names. Enum values use their exact names as strings. Examples: await win.performAction(id, \"Value.SetValue\", \"hello\"); await win.performAction(id, \"Window.SetWindowVisualState\", \"Normal\"); await win.performAction(id, \"Transform.Resize\", { width: 800, height: 600 }).",
        ),
        _ => None,
    }
}

/// Transform one catalog line the way the TypeScript regex replacement does:
/// lines starting with `- method(` are rewritten; other content is preserved.
fn transform_line(line: &str) -> String {
    let Some(rest) = line.strip_prefix("- ") else {
        return line.to_string();
    };
    let method_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(rest.len());
    let method = &rest[..method_len];
    if method.is_empty() || !rest[method_len..].starts_with('(') {
        return line.to_string();
    }
    let Some(detail) = method_detail(method) else {
        return line.to_string();
    };
    if method == "getAccessibilityTree" || method == "paste" {
        // Strip from the first ` — ` onward, then append ` — detail`.
        let base = match line.find(" \u{2014} ") {
            Some(index) => &line[..index],
            None => line,
        };
        format!("{base} \u{2014} {detail}")
    } else {
        format!("{line} {detail}")
    }
}

/// Compose the native operation instructions exactly as `GUIDANCE` in guidance.ts:
/// the platform paragraph, a blank line, then the shared catalog with Windows details.
pub fn guidance() -> String {
    let catalog = COMMON_GUIDANCE
        .split('\n')
        .map(transform_line)
        .collect::<Vec<_>>()
        .join("\n");
    format!("{PLATFORM_GUIDANCE}\n\n{catalog}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guidance_prefaces_platform_text_before_the_catalog() {
        let value = guidance();
        assert!(value.starts_with(PLATFORM_GUIDANCE));
        assert!(value[PLATFORM_GUIDANCE.len()..].starts_with("\n\nUse cua to observe"));
    }

    #[test]
    fn get_app_detail_extends_the_signature_line() {
        let value = guidance();
        let line = value
            .lines()
            .find(|line| line.starts_with("- cua.getApp("))
            .expect("getApp line");
        assert!(line.ends_with("starts the application only when it is not running."));
        assert!(line.contains("obtain consent"));
    }

    #[test]
    fn find_apps_detail_marks_it_unimplemented() {
        let value = guidance();
        let line = value
            .lines()
            .find(|line| line.starts_with("- cua.findApps("))
            .expect("findApps line");
        assert!(line.ends_with("pass a known absolute .exe path to getApp."));
    }

    #[test]
    fn accessibility_tree_detail_replaces_the_entry_tail() {
        let value = guidance();
        let line = value
            .lines()
            .find(|line| line.starts_with("- getAccessibilityTree("))
            .expect("tree line");
        // The shared tail after the first em dash is replaced, not appended.
        assert!(!line.contains("details adds identifiers"));
        assert!(line.contains(" \u{2014} Set the node count or depth for one read."));
        assert!(line.ends_with("not a prohibition on attempting an operation."));
    }

    #[test]
    fn paste_detail_replaces_the_entry_tail() {
        let value = guidance();
        let line = value
            .lines()
            .find(|line| line.starts_with("- paste("))
            .expect("paste line");
        assert!(!line.contains("restoring prior clipboard contents"));
        assert!(line.contains(" \u{2014} Write text or HTML to the system clipboard"));
    }

    #[test]
    fn untransformed_methods_keep_their_lines() {
        let value = guidance();
        let line = value
            .lines()
            .find(|line| line.starts_with("- scroll("))
            .expect("scroll line");
        assert!(line.ends_with("positive values reveal content above or left."));
    }
}
