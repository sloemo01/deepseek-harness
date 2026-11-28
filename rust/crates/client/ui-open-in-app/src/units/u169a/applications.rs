//! Nameable application ids shared by the button and its keyboard command.

/// Label keys for applications supported by this client (`APP_LABEL_KEY`).
///
/// Values are keys of the `open-in-app` locale namespace. Host catalog ids
/// absent from this table are not nameable and never reach a control or menu.
pub fn app_label_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "finder" => "app.finder",
        "explorer" => "app.explorer",
        "filemanager" => "app.filemanager",
        "cursor" => "app.cursor",
        "vscode" => "app.vscode",
        "vscodeinsiders" => "app.vscodeinsiders",
        "windsurf" => "app.windsurf",
        "zed" => "app.zed",
        "sublimetext" => "app.sublimetext",
        "xcode" => "app.xcode",
        "androidstudio" => "app.androidstudio",
        "intellij" => "app.intellij",
        "pycharm" => "app.pycharm",
        "webstorm" => "app.webstorm",
        "phpstorm" => "app.phpstorm",
        "goland" => "app.goland",
        "rider" => "app.rider",
        "rustrover" => "app.rustrover",
        "fork" => "app.fork",
        "sourcetree" => "app.sourcetree",
        "github" => "app.github",
        "tower" => "app.tower",
        "gitkraken" => "app.gitkraken",
        "smartgit" => "app.smartgit",
        "sublimemerge" => "app.sublimemerge",
        "ghostty" => "app.ghostty",
        "warp" => "app.warp",
        "iterm" => "app.iterm",
        "kitty" => "app.kitty",
        "terminal" => "app.terminal",
        "windowsterminal" => "app.windowsterminal",
        "gitbash" => "app.gitbash",
        "gnometerminal" => "app.gnometerminal",
        "konsole" => "app.konsole",
        _ => return None,
    })
}

/// Host route paths shared verbatim with `dsh-host-open-in-app/shared`.
pub mod routes {
    /// GET route serving the probed application ids (`OPEN_IN_APP_APPS_PATH`).
    pub const APPS_PATH: &str = "/open-in-app/apps";
    /// Browser-relative form of [`APPS_PATH`] (`OPEN_IN_APP_APPS_ROUTE`).
    pub const APPS_ROUTE: &str = "open-in-app/apps";
    /// GET prefix serving one PNG bundle icon per application id.
    pub const ICON_PREFIX_PATH: &str = "/open-in-app/icon";
    /// Browser-relative form of [`ICON_PREFIX_PATH`].
    pub const ICON_PREFIX_ROUTE: &str = "open-in-app/icon";
    /// POST route launching one application on one workspace directory.
    pub const OPEN_PATH: &str = "/open-in-app/open";
    /// Browser-relative form of [`OPEN_PATH`].
    pub const OPEN_ROUTE: &str = "open-in-app/open";
}
