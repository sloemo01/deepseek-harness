# 官方插件推荐

[English](README.md) | 中文

操作卡片所属模块实现 `Cards`，并通过 `Registrations` 注册全局启用操作。向每个处理函数传入活动根会话和已记录的卡片 ID。在做出任何决定前先进行协调，包括关闭卡片。随包提供、仅向模型开放的 `official-plugins` skill（技能）由操作卡片功能开关控制。使用 `describe` 生成本地化的卡片详情。

基于配置档的插件管理器实现 `Catalog` 和 `PluginManager`。插件管理器负责已接受的启用操作。如果协调过程卸载此使用方，使用方会停止等待，并记录 `unconfirmed`。后续操作会再次检查已安装的插件选项。
