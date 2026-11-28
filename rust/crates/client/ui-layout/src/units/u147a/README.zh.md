# 原生框架布局

[English](README.md) | 中文

使用窗口专属的 `Layout` 和 `ShellSlots` 渲染器挂载 `Shell`。新增和移除面板时提供带品牌类型的 `PanelId` 值。不选面板即可显示对话而不更改当前 Session（会话）。右栏内容独立报告其呈现状态，不受是否为其预留列的影响。框架响应视口变化、抽屉关闭和列宽调整；窗口的负责人持久化 `LayoutChange` 的宽度并绑定 `ToggleSidebar`。通过 `ShellChrome` 提供 Windows 标题栏留白和动效、透明度偏好。窗口边框控件、对话、侧栏内容和覆盖层仍由窗口的负责人提供。

## UI 基础集成

窗口层使用 UI 主题及基础组件的接口，为各贡献视图传递本地化标签。会话与连接层负责授权、持久化和传输的生命周期；呈现适配器读取其快照并发起文档所列的操作。产品 UI 仅使用原生 GPUI。现有 JavaScript 插件只能使用旧版兼容接口，不得使用浏览器或 WebView 渲染器。

单元的归属以 `rust/migration/lanes.json` 中初始的 UI 基础分工为准，再去除 `rust/migration/shared-support-assignments.json` 中分配给支持人员的范围。已转交范围里的早期文件仍由新负责人使用。各包的 README 说明集成入口和调用方仍承担的职责。
