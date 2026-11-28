//! Agent-preset locale dictionaries (`settings.agentPreset`), generated verbatim
//! from `locales.ts` and `guide-locales.ts` (every key, all eight languages).

/// Every key the agent-preset surfaces render, in `en` declaration order.
pub const KEYS: [&str; 47] = [
    "modeExplanation",
    "howToUse",
    "guideSections",
    "guideExampleTask",
    "guideCopy",
    "guideCopied",
    "guideFootnotes",
    "guideStandardIntro",
    "guideStandardExplanation",
    "guideStandardUsage",
    "guidePtcIntro",
    "guidePtcExplanation",
    "guidePtcUsage",
    "guideMinimalIntro",
    "guideMinimalExplanation",
    "guideMinimalUsage",
    "guideCordisIntro",
    "guideCordisExplanation",
    "guideCordisUsage",
    "builtInGroup",
    "customGroup",
    "sectionIntro",
    "seatHint",
    "headerHint",
    "nav",
    "setDefault",
    "view",
    "presetStandardName",
    "presetStandardDescription",
    "presetPtcName",
    "presetPtcDescription",
    "presetMinimalName",
    "presetMinimalDescription",
    "presetCordisName",
    "presetCordisDescription",
    "inUse",
    "noDescription",
    "brokenBadge",
    "switchRefused",
    "standardUnavailable",
    "close",
    "creatorDraft",
    "createPlugin",
    "createPluginDescription",
    "createPluginChecking",
    "createPluginUnavailable",
    "createPluginMissing",
];

/// Curated guide keys (`PresetGuideKey`), merged into the same namespace.
pub const GUIDE_KEYS: [&str; 19] = [
    "modeExplanation",
    "howToUse",
    "guideSections",
    "guideExampleTask",
    "guideCopy",
    "guideCopied",
    "guideFootnotes",
    "guideStandardIntro",
    "guideStandardExplanation",
    "guideStandardUsage",
    "guidePtcIntro",
    "guidePtcExplanation",
    "guidePtcUsage",
    "guideMinimalIntro",
    "guideMinimalExplanation",
    "guideMinimalUsage",
    "guideCordisIntro",
    "guideCordisExplanation",
    "guideCordisUsage",
];

/// `(language, key, message)` rows for every supported language.
pub const MESSAGES: &[(&str, &str, &str)] = &[
    ("en", "modeExplanation", r#"Mode details"#),
    ("en", "howToUse", r#"How to use"#),
    ("en", "guideSections", r#"Guide sections"#),
    ("en", "guideExampleTask", r#"Example task"#),
    ("en", "guideCopy", r#"Copy"#),
    ("en", "guideCopied", r#"Copied"#),
    ("en", "guideFootnotes", r#"Footnotes"#),
    (
        "en",
        "guideStandardIntro",
        r#"Choose Standard mode when starting a new task. Describe what you want to accomplish, point to the relevant files, and explain how to check the result."#,
    ),
    (
        "en",
        "guideStandardExplanation",
        r#"### How it works

The agent calls tools directly to read and edit files, search, and run terminal commands. It includes Skills, planning, goals, subagents, workflows, plugin management, read-only runtime inspection, and context compaction.

For questions about DSH and plugin or preset work you request, the dsh-doc skill guides the agent to the installed documentation and source. Its instructions load only when requested or relevant; loading it does not change files, tools, or the profile.

### When to choose it

Start here for everyday coding, file work, and research. Standard mode can also write scripts and process files in batches. PTC changes how tool calls are organized; it is not required for batch tasks."#,
    ),
    (
        "en",
        "guideStandardUsage",
        r#"### Fix a bug

> Find out why submitting the search form twice makes the results disappear. Fix it and run the relevant tests. Explain the cause and what changed.

Expected output: a code change, the relevant test results, and an explanation of the cause.

### Organize project notes

> Read the Markdown notes in this project. Summarize the agreed decisions and open questions, with links to the source files.

Expected output: a summary with references that you can check against the original notes."#,
    ),
    (
        "en",
        "guidePtcIntro",
        r#"Choose PTC mode when starting a new task. Specify the input files, processing rules, and output format. The agent writes the code."#,
    ),
    (
        "en",
        "guidePtcExplanation",
        r#"### How tools are called

PTC means Programmatic Tool Calling. In this built-in preset, the agent uses run_code to write a TypeScript program that calls tools through a generated SDK. The program can use loops, conditions, error handling, and concurrent calls where appropriate.

### What reaches the model

Tool results first reach the program, which can filter and combine them. The model receives what the program prints or returns; image results are attached separately. Nested tool calls are still recorded and remain subject to tool permissions.

### Compared with Standard mode

Both modes can handle coding and batch tasks. Standard mode exposes individual tools directly; PTC organizes tool calls in code. The current PTC preset leaves the workflow tool disabled. Speed and token use depend on the task and how the program handles its results."#,
    ),
    (
        "en",
        "guidePtcUsage",
        r#"### Check a set of configuration files

> Check all JSON files in configs/. List missing required fields and invalid values against schema.json. Save a CSV with one row per issue. Include unreadable files in the report and keep checking the rest. Leave the original files unchanged.

Expected output: an issue summary and a CSV report. The program can repeat the same checks, handle individual failures, and collect the results.

### Summarize error logs

> Analyze the log files in logs/. Group errors by service and error type. Show the ten most frequent groups and one example from each. Save the full counts to a CSV.

Expected output: the top error groups and a complete count table. Intermediate data can be aggregated in the program before the summary reaches the model."#,
    ),
    (
        "en",
        "guideMinimalIntro",
        r#"Choose Minimal mode for a new task. For a comparison, hold the model, permissions, input, and starting workspace state constant across runs."#,
    ),
    (
        "en",
        "guideMinimalExplanation",
        r#"### What is included

One persistent shell tool, read_image, and a fixed system prompt. Image reading requires an image-capable model. Older history is compacted automatically under context pressure; use /compact while the agent is idle to compact it manually. The built-in preset does not load Skills, planning, or the standard runtime context.

### When to choose it

Use it as a baseline for experiments and comparisons. It can still read files and execute scripts through shell commands, but offers fewer built-in ways to manage a long task. Fewer tools does not necessarily make it easier for a beginner."#,
    ),
    (
        "en",
        "guideMinimalUsage",
        r#"### Compare performance on a small bug fix

> Run the tests for this project, find the cause of the failure, and make the smallest fix. Run the relevant tests again and report the result.

Run the same task separately in Standard and Minimal modes from the same starting state. Compare task completion, tool calls, and the resulting changes. Minimal mode performs the work through terminal commands."#,
    ),
    (
        "en",
        "guideCordisIntro",
        r#"Choose Creator mode for a new task. Describe the capability you want, where it should appear, and how you will verify it."#,
    ),
    (
        "en",
        "guideCordisExplanation",
        r#"### What you can create

Creator mode focuses on customizing DSH. It shares read-only runtime inspection and dsh-doc guidance with Standard mode. The agent can create a plugin that adds a capability or UI, or a preset that combines tools and prompts for a particular job.

### Plugins and modes

A plugin adds capabilities to DSH, such as a tool, a service connection, or a UI entry. A mode is an agent preset that selects tools and defines how the agent works in a task. A plugin can be included in a custom preset.

### How the result takes effect

Ask the agent to install and verify the result, not just generate source code. A plugin may load immediately or require a restart, depending on what it changes. A newly created preset is selected when starting a new task."#,
    ),
    (
        "en",
        "guideCordisUsage",
        r#"### Add a UI

> Create a DSH plugin that adds a project notes entry to the sidebar. Let me browse the Markdown files in this workspace and preview a selected note. Install it and verify that the page opens.

Expected output: an installed plugin with a working entry and preview page, plus any remaining activation steps.

### Add a tool

> Create a plugin with a tool that reads this project’s test report and summarizes the failed tests. Register it and verify it with a sample report.

Expected output: a plugin with a callable tool and a verified sample call.

### Create my own mode

> Create a “Code review” mode based on Standard mode. Have it prioritize potential bugs and test gaps, cite file paths and lines, and ask before modifying files. Save it as a selectable preset.

Expected output: a custom preset for new tasks. These review instructions guide the agent; permission settings determine which actions it can execute."#,
    ),
    ("en", "builtInGroup", r#"Built-in"#),
    ("en", "customGroup", r#"Custom"#),
    (
        "en",
        "sectionIntro",
        r#"Choose the agent’s tools and how it works. Use Standard mode for everyday tasks, or Creator mode to add capabilities to DSH."#,
    ),
    (
        "en",
        "seatHint",
        r#"Choose the agent preset for your new task"#,
    ),
    (
        "en",
        "headerHint",
        r#"The agent preset chosen when this task started"#,
    ),
    ("en", "nav", r#"Agent presets"#),
    ("en", "setDefault", r#"Set as new task default"#),
    ("en", "view", r#"View configuration"#),
    ("en", "presetStandardName", r#"Standard mode"#),
    (
        "en",
        "presetStandardDescription",
        r#"Work with code, files, and information. Suitable for most tasks, with search, editing, terminal commands, and other tools available as needed."#,
    ),
    ("en", "presetPtcName", r#"PTC mode"#),
    (
        "en",
        "presetPtcDescription",
        r#"Includes all Standard mode capabilities. Better suited to tasks that call tools in batches and then filter, organize, deduplicate, count, or summarize the results."#,
    ),
    ("en", "presetMinimalName", r#"Minimal mode"#),
    (
        "en",
        "presetMinimalDescription",
        r#"The agent uses a terminal and image reading, with context compaction. Useful for testing and comparing its basic performance."#,
    ),
    ("en", "presetCordisName", r#"Creator mode"#),
    (
        "en",
        "presetCordisDescription",
        r#"Customize DSH through conversation. Let the agent write plugins that add features or UI, or combine tools and prompts to create your own mode."#,
    ),
    ("en", "inUse", r#"New task default"#),
    ("en", "noDescription", r#"No description."#),
    ("en", "brokenBadge", r#"Failed to load"#),
    (
        "en",
        "switchRefused",
        r#"Could not switch to {name}: {reason}"#,
    ),
    (
        "en",
        "standardUnavailable",
        r#"Standard mode is unavailable. Restore it or choose another available mode."#,
    ),
    ("en", "close", r#"Close"#),
    (
        "en",
        "creatorDraft",
        r#"Let the agent help me create a preset"#,
    ),
    ("en", "createPlugin", r#"Let the agent create a plugin"#),
    (
        "en",
        "createPluginDescription",
        r#"Enter Creator mode and make your own DSH plugin"#,
    ),
    (
        "en",
        "createPluginChecking",
        r#"Checking whether Creator mode is available"#,
    ),
    (
        "en",
        "createPluginUnavailable",
        r#"Temporarily unavailable. Reopen this menu to retry"#,
    ),
    (
        "en",
        "createPluginMissing",
        r#"Creator mode is not included in this configuration"#,
    ),
    ("zh", "modeExplanation", r#"模式说明"#),
    ("zh", "howToUse", r#"如何使用"#),
    ("zh", "guideSections", r#"帮助内容"#),
    ("zh", "guideExampleTask", r#"示例任务"#),
    ("zh", "guideCopy", r#"复制"#),
    ("zh", "guideCopied", r#"已复制"#),
    ("zh", "guideFootnotes", r#"脚注"#),
    (
        "zh",
        "guideStandardIntro",
        r#"新建任务时选择「标准模式」，说明要完成什么、相关文件在哪里，以及怎样判断任务完成。"#,
    ),
    (
        "zh",
        "guideStandardExplanation",
        r#"### 工作方式

Agent 直接调用工具来读写文件、检索资料和执行终端命令。包含 Skills、计划、目标、子 Agent、工作流、插件管理、只读运行时检查和上下文压缩等能力。

对于 DSH 相关问题以及你要求的插件或预设工作，dsh-doc skill 引导 Agent 查阅已安装的文档和源码。其指令仅在被要求加载或与当前任务相关时加载；加载该 skill 不会改变文件、工具或 profile。

### 什么时候选

日常编程、文件处理和资料整理可以从这里开始。标准模式也能编写脚本、批量处理文件；PTC 改变的是工具调用方式，批量任务并不必须使用 PTC。"#,
    ),
    (
        "zh",
        "guideStandardUsage",
        r#"### 修复一个问题

> 搜索表单连续提交两次后，结果会消失。请定位原因、修复问题并运行相关测试，最后说明原因和修改内容。

预期产出：代码修改、相关测试结果，以及问题原因说明。

### 整理项目资料

> 阅读项目中的 Markdown 记录，整理已经达成的结论和仍待确认的问题，并附上对应文件链接。

预期产出：一份带来源引用的总结，方便回到原文核对。"#,
    ),
    (
        "zh",
        "guidePtcIntro",
        r#"新建任务时选择「PTC 模式」，说明输入文件、处理规则和输出格式。代码由 Agent 编写。"#,
    ),
    (
        "zh",
        "guidePtcExplanation",
        r#"### 怎样调用工具

PTC 是 Programmatic Tool Calling，即通过程序调用工具。当前内置预设让 Agent 通过 run_code 编写 TypeScript 程序，使用生成的工具 SDK 发起调用。程序可以组织循环、条件判断、错误处理，以及适合并发执行的调用。

### 哪些结果交给模型

工具返回的数据先交给程序，经过筛选、计算或合并，再通过输出或返回值交给模型；图片结果会另行附加。程序中的工具调用仍会被记录，也仍受工具权限约束。

### 与标准模式的区别

两种模式都能编程、批量处理文件。标准模式直接向模型提供各个工具；PTC 让模型用代码组织工具调用。当前 PTC 预设未启用 workflow 工具。速度和 token 用量取决于具体任务与结果处理方式。"#,
    ),
    (
        "zh",
        "guidePtcUsage",
        r#"### 批量检查配置文件

> 检查 configs/ 下所有 JSON 文件，按照 schema.json 找出缺失字段和不合法的值。每个问题写成 CSV 中的一行；读取失败的文件也记入报告，继续检查其余文件。保留原文件。

预期产出：问题汇总和一份 CSV 报告。程序可以对多份文件执行相同检查，处理单个文件的失败，再汇总结果。

### 汇总错误日志

> 分析 logs/ 下的日志，按服务和错误类型统计次数，列出出现最多的十类错误，每类保留一条示例。完整统计另存为 CSV。

预期产出：高频错误摘要和完整统计表。中间数据可以先在程序中聚合，再把汇总交给模型。"#,
    ),
    (
        "zh",
        "guideMinimalIntro",
        r#"新建任务时选择「极简模式」。做对照测试时，保持模型、权限、任务输入和工作区起始状态一致。"#,
    ),
    (
        "zh",
        "guideMinimalExplanation",
        r#"### 保留哪些能力

提供持久 Shell 和 read_image 工具，并使用固定系统提示词。读取图片需要支持图片输入的模型。上下文压力达到阈值时自动压缩较早历史；Agent 空闲时可输入 /compact 手动压缩。内置预设不加载 Skills、计划，也不注入标准运行时上下文。

### 什么时候选

适合作为实验和对照测试的基线。Agent 仍能通过终端命令读写文件、运行脚本，但缺少管理长任务的内置辅助能力。工具少，不代表对新手更容易。"#,
    ),
    (
        "zh",
        "guideMinimalUsage",
        r#"### 对比基础修复表现

> 运行这个项目的测试，找出失败原因，做最小修复，再运行相关测试并报告结果。

分别用标准模式和极简模式，从相同的工作区状态执行这条任务，对比完成情况、工具调用和最终修改。极简模式会通过终端命令完成这些操作。"#,
    ),
    (
        "zh",
        "guideCordisIntro",
        r#"新建任务时选择「创造模式」，说明希望增加什么能力、从哪里使用，以及怎样验证效果。"#,
    ),
    (
        "zh",
        "guideCordisExplanation",
        r#"### 可以创造什么

创造模式专注于定制 DSH。它与标准模式共用只读运行时检查和 dsh-doc 指引。Agent 可以创建插件来添加能力或界面，也可以创建预设，为特定工作组合工具和提示词。

### 插件与模式的关系

插件为 DSH 增加能力，例如工具、服务连接或界面入口。模式是一份 Agent 预设，用来选择任务可用的工具，并约定 Agent 的工作方式。自定义模式中也可以使用自己开发的插件。

### 怎样让成果生效

可以要求 Agent 完成安装并验证实际效果。插件可能即时加载，也可能需要重启，取决于修改内容；新建的模式在创建新任务时选择。"#,
    ),
    (
        "zh",
        "guideCordisUsage",
        r#"### 添加一个界面

> 帮我写一个 DSH 插件，在侧栏增加「项目笔记」入口，列出当前工作区的 Markdown 文件，点击后能预览内容。完成安装并验证页面能打开。

预期产出：带侧栏入口和预览页的插件，以及仍需完成的生效步骤。

### 添加一个工具

> 写一个插件，提供读取项目测试报告、汇总失败用例的工具。注册工具，并用一份示例报告验证调用结果。

预期产出：可调用的新工具，以及一次示例调用的验证结果。

### 创建自己的模式

> 基于标准模式创建「代码审查」模式，优先检查潜在错误和测试缺口，指出文件与行号，修改文件前先询问我。保存成可选择的预设。

预期产出：可在新任务中选择的自定义模式。审查要求用于指导 Agent，实际可执行的操作仍由权限设置决定。"#,
    ),
    ("zh", "builtInGroup", r#"内置"#),
    ("zh", "customGroup", r#"自定义"#),
    (
        "zh",
        "sectionIntro",
        r#"选择 Agent 的工具和工作方式。日常任务用「标准模式」，扩展 DSH 的能力用「创造模式」。"#,
    ),
    ("zh", "seatHint", r#"选择新任务使用的 Agent 预设"#),
    (
        "zh",
        "headerHint",
        r#"本任务的 Agent 预设，在任务开始时确定"#,
    ),
    ("zh", "nav", r#"Agent 预设"#),
    ("zh", "setDefault", r#"设为新任务默认"#),
    ("zh", "view", r#"查看配置"#),
    ("zh", "presetStandardName", r#"标准模式"#),
    (
        "zh",
        "presetStandardDescription",
        r#"处理代码、文件和资料，适合大多数任务。Agent 会按需使用检索、编辑和终端等工具。"#,
    ),
    ("zh", "presetPtcName", r#"PTC 模式"#),
    (
        "zh",
        "presetPtcDescription",
        r#"包含标准模式的所有能力，更适合批量调用工具，并对结果进行筛选、整理、去重、统计或汇总的任务。"#,
    ),
    ("zh", "presetMinimalName", r#"极简模式"#),
    (
        "zh",
        "presetMinimalDescription",
        r#"Agent 使用终端和图片读取工具，并支持上下文压缩，适合测试和对比其基础表现。"#,
    ),
    ("zh", "presetCordisName", r#"创造模式"#),
    (
        "zh",
        "presetCordisDescription",
        r#"用对话定制 DSH：让 Agent 编写插件，添加新功能或界面；也能组合工具和提示词，创建自己的模式。"#,
    ),
    ("zh", "inUse", r#"新任务默认"#),
    ("zh", "noDescription", r#"暂无描述。"#),
    ("zh", "brokenBadge", r#"加载失败"#),
    ("zh", "switchRefused", r#"无法切换到「{name}」：{reason}"#),
    (
        "zh",
        "standardUnavailable",
        r#"标准模式不可用，请恢复该模式或选择其他可用模式。"#,
    ),
    ("zh", "close", r#"关闭"#),
    ("zh", "creatorDraft", r#"让 Agent 帮我创建预设模式"#),
    ("zh", "createPlugin", r#"让 Agent 创建插件"#),
    (
        "zh",
        "createPluginDescription",
        r#"进入创造模式，制作属于你的 DSH 插件"#,
    ),
    ("zh", "createPluginChecking", r#"正在确认创造模式是否可用"#),
    (
        "zh",
        "createPluginUnavailable",
        r#"暂时不可用，请重新打开菜单重试"#,
    ),
    ("zh", "createPluginMissing", r#"当前配置未提供创造模式"#),
    ("ja", "modeExplanation", r#"モードの詳細"#),
    ("ja", "howToUse", r#"使い方"#),
    ("ja", "guideSections", r#"ガイドのセクション"#),
    ("ja", "guideExampleTask", r#"タスク例"#),
    ("ja", "guideCopy", r#"コピー"#),
    ("ja", "guideCopied", r#"コピーしました"#),
    ("ja", "guideFootnotes", r#"脚注"#),
    (
        "ja",
        "guideStandardIntro",
        r#"新しいタスクを始めるときは標準モードを選びます。達成したいことを説明し、関連するファイルを示し、結果の確認方法を伝えてください。"#,
    ),
    (
        "ja",
        "guideStandardExplanation",
        r#"### 仕組み

エージェントはツールを直接呼び出してファイルの読み取りや編集、検索、ターミナルコマンドの実行を行います。スキル、計画、目標、サブエージェント、ワークフロー、プラグイン管理、読み取り専用のランタイム検査、コンテキストの圧縮に対応しています。

### 選ぶべき場面

日々のコーディング、ファイル作業、調査はまずここから始めてください。標準モードではスクリプトの作成やファイルの一括処理も行えます。PTC はツール呼び出しの構成を変えるものであり、一括処理に必須ではありません。"#,
    ),
    (
        "ja",
        "guideStandardUsage",
        r#"### バグを修正する

> 検索フォームを二度送信すると結果が消える原因を調べてください。修正して関連するテストを実行し、原因と変更内容を説明してください。

期待される出力: コードの変更、関連するテスト結果、原因の説明。

### プロジェクトのメモを整理する

> このプロジェクト内の Markdown メモを読み、合意された決定と未解決の課題を、元ファイルへのリンク付きで要約してください。

期待される出力: 元のメモと照合できる参照付きの要約。"#,
    ),
    (
        "ja",
        "guidePtcIntro",
        r#"新しいタスクを始めるときは PTC モードを選びます。入力ファイル、処理ルール、出力形式を指定してください。コードはエージェントが書きます。"#,
    ),
    (
        "ja",
        "guidePtcExplanation",
        r#"### ツールの呼び出され方

PTC は Programmatic Tool Calling の略です。この組み込みプリセットでは、エージェントは run_code を使い、生成された SDK 経由でツールを呼び出す TypeScript プログラムを書きます。プログラムではループ、条件分岐、エラー処理、必要に応じて並行呼び出しを利用できます。

### モデルに届くもの

ツールの結果はまずプログラムに届き、そこでフィルタリングや結合ができます。モデルが受け取るのはプログラムが出力または返した内容です。画像の結果は別途添付されます。ネストされたツール呼び出しも記録され、ツール権限の対象のままです。

### 標準モードとの比較

どちらのモードもコーディングや一括処理のタスクを扱えます。標準モードは個々のツールを直接公開し、PTC はツール呼び出しをコードで整理します。現在の PTC プリセットではワークフローツールが無効になっています。速度とトークン消費はタスクやプログラムの結果の扱い方によって変わります。"#,
    ),
    (
        "ja",
        "guidePtcUsage",
        r#"### 設定ファイルのセットを検証する

> configs/ 内のすべての JSON ファイルを検査してください。schema.json に基づき、必須フィールドの欠落と無効な値を一覧にしてください。問題ごとに 1 行の CSV を保存してください。読み取れないファイルもレポートに含め、残りの検査は続けてください。元のファイルは変更しないでください。

期待される出力: 問題の要約と CSV レポート。プログラムは同じ検査を繰り返し、個々の失敗に対処し、結果を集約できます。

### エラーログを要約する

> logs/ 内のログファイルを分析してください。エラーをサービスとエラー種別でグループ化し、頻度上位 10 グループと各 1 件の例を示してください。完全な件数を CSV に保存してください。

期待される出力: 上位のエラーグループと完全な件数表。中間データは要約がモデルに届く前にプログラム内で集約できます。"#,
    ),
    (
        "ja",
        "guideMinimalIntro",
        r#"新しいタスクには最小モードを選びます。比較を行う場合は、モデル、権限、入力、開始時のワークスペース状態を実行間で一定に保ってください。"#,
    ),
    (
        "ja",
        "guideMinimalExplanation",
        r#"### 含まれるもの

永続的なシェルツール 1 つ、read_image、固定のシステムプロンプト。画像の読み取りには画像対応モデルが必要です。古い履歴はコンテキストの負荷に応じて自動的に圧縮されます。エージェントがアイドル状態のときに /compact を使えば手動で圧縮できます。この組み込みプリセットはスキル、計画、標準のランタイムコンテキストを読み込みません。

### 選ぶべき場面

実験や比較のベースラインとして使用します。シェルコマンド経由でファイルの読み取りやスクリプトの実行はできますが、長いタスクを管理するための組み込み手段は少なくなります。ツールが少ないからといって、初心者にとって必ずしも簡単になるわけではありません。"#,
    ),
    (
        "ja",
        "guideMinimalUsage",
        r#"### 小さなバグ修正で性能を比較する

> このプロジェクトのテストを実行し、失敗の原因を見つけて最小限の修正をしてください。関連するテストを再度実行し、結果を報告してください。

同じ開始状態から、標準モードと最小モードで同じタスクを別々に実行します。タスクの完了状況、ツール呼び出し、生じた変更を比較してください。最小モードはターミナルコマンドを通じて作業を行います。"#,
    ),
    (
        "ja",
        "guideCordisIntro",
        r#"新しいタスクにはクリエイターモードを選びます。実現したい機能、表示される場所、確認方法を説明してください。"#,
    ),
    (
        "ja",
        "guideCordisExplanation",
        r#"### 作成できるもの

クリエイターモードは DSH のカスタマイズに重点を置いています。読み取り専用のランタイム検査と dsh-doc のガイドを標準モードと共有しています。エージェントは機能や UI を追加するプラグインを作成することも、特定の作業向けにツールとプロンプトを組み合わせたプリセットを作成することもできます。

### プラグインとモード

プラグインはツール、サービス接続、UI エントリなど、DSH に機能を追加します。モードはエージェントプリセットであり、ツールを選択し、タスク内でのエージェントの動作を定義します。プラグインはカスタムプリセットに含めることができます。

### 結果を反映させる方法

ソースコードを生成するだけでなく、エージェントにインストールと確認を依頼してください。プラグインは変更内容によっては即座に読み込まれるか、再起動が必要になる場合があります。新しく作成したプリセットは、新しいタスクを始めるときに選択されます。"#,
    ),
    (
        "ja",
        "guideCordisUsage",
        r#"### UI を追加する

> サイドバーにプロジェクトメモのエントリを追加する DSH プラグインを作成してください。このワークスペース内の Markdown ファイルを閲覧でき、選択したメモをプレビューできるようにしてください。インストールしてページが開くことを確認してください。

期待される出力: 動作するエントリとプレビューページを備えた、インストール済みのプラグイン。残っている有効化手順があればそれも含みます。

### ツールを追加する

> このプロジェクトのテストレポートを読み、失敗したテストを要約するツールを備えたプラグインを作成してください。登録し、サンプルのレポートで確認してください。

期待される出力: 呼び出し可能なツールを備えたプラグインと、確認済みのサンプル呼び出し。

### 独自のモードを作成する

> 標準モードをベースに「コードレビュー」モードを作成してください。潜在的なバグとテストの不足を優先し、ファイルパスと行番号を示し、ファイルを変更する前に確認を求めるようにしてください。選択可能なプリセットとして保存してください。

期待される出力: 新しいタスク用のカスタムプリセット。これらのレビュー指示はエージェントを導くものであり、実行できる操作は権限設定によって決まります。"#,
    ),
    ("ja", "builtInGroup", r#"組み込み"#),
    ("ja", "customGroup", r#"カスタム"#),
    (
        "ja",
        "sectionIntro",
        r#"エージェントのツールと動作を選択します。日々のタスクには標準モードを、DSH に機能を追加するにはクリエイターモードを使用してください。"#,
    ),
    (
        "ja",
        "seatHint",
        r#"新しいタスクで使用するエージェントプリセットを選択"#,
    ),
    (
        "ja",
        "headerHint",
        r#"このタスクの開始時に選択されたエージェントプリセット"#,
    ),
    ("ja", "nav", r#"エージェントプリセット"#),
    ("ja", "setDefault", r#"新しいタスクの既定に設定"#),
    ("ja", "view", r#"設定を表示"#),
    ("ja", "presetStandardName", r#"標準モード"#),
    (
        "ja",
        "presetStandardDescription",
        r#"コード、ファイル、情報を扱います。検索、編集、ターミナルコマンドなどのツールを必要に応じて利用でき、ほとんどのタスクに適しています。"#,
    ),
    ("ja", "presetPtcName", r#"PTC モード"#),
    (
        "ja",
        "presetPtcDescription",
        r#"標準モードのすべての機能を含みます。ツールを一括で呼び出し、その結果を絞り込み、整理、重複排除、集計、要約するタスクに適しています。"#,
    ),
    ("ja", "presetMinimalName", r#"最小モード"#),
    (
        "ja",
        "presetMinimalDescription",
        r#"エージェントはターミナルと画像読み取りを使用し、コンテキスト圧縮にも対応します。基本的な性能のテストや比較に役立ちます。"#,
    ),
    ("ja", "presetCordisName", r#"クリエイターモード"#),
    (
        "ja",
        "presetCordisDescription",
        r#"会話を通じて DSH をカスタマイズします。機能や UI を追加するプラグインをエージェントに書かせたり、ツールとプロンプトを組み合わせて独自のモードを作成したりできます。"#,
    ),
    ("ja", "inUse", r#"新しいタスクの既定"#),
    ("ja", "noDescription", r#"説明はありません。"#),
    ("ja", "brokenBadge", r#"読み込みに失敗"#),
    (
        "ja",
        "switchRefused",
        r#"{name} に切り替えられませんでした: {reason}"#,
    ),
    (
        "ja",
        "standardUnavailable",
        r#"標準モードは利用できません。復元するか、利用可能な別のモードを選択してください。"#,
    ),
    ("ja", "close", r#"閉じる"#),
    (
        "ja",
        "creatorDraft",
        r#"エージェントにプリセット作成を手伝ってもらう"#,
    ),
    (
        "ja",
        "createPlugin",
        r#"エージェントにプラグインを作成してもらう"#,
    ),
    (
        "ja",
        "createPluginDescription",
        r#"クリエイターモードに入り、独自の DSH プラグインを作成"#,
    ),
    (
        "ja",
        "createPluginChecking",
        r#"クリエイターモードが利用可能か確認中"#,
    ),
    (
        "ja",
        "createPluginUnavailable",
        r#"一時的に利用できません。このメニューを開き直して再試行してください"#,
    ),
    (
        "ja",
        "createPluginMissing",
        r#"この構成にはクリエイターモードが含まれていません"#,
    ),
    ("es", "modeExplanation", r#"Detalles del modo"#),
    ("es", "howToUse", r#"como usar"#),
    ("es", "guideSections", r#"Secciones de guía"#),
    ("es", "guideExampleTask", r#"Tarea de ejemplo"#),
    ("es", "guideCopy", r#"Copiar"#),
    ("es", "guideCopied", r#"Copiado"#),
    ("es", "guideFootnotes", r#"Notas a pie de página"#),
    (
        "es",
        "guideStandardIntro",
        r#"Elija el modo Estándar al iniciar una nueva tarea. Describe lo que quieres lograr, señala los archivos relevantes y explica cómo verificar el resultado."#,
    ),
    (
        "es",
        "guideStandardExplanation",
        r#"### Cómo funciona



El agente llama a herramientas directamente para leer y editar archivos, buscar y ejecutar comandos de terminal. Incluye habilidades, planificación, objetivos, subagentes, flujos de trabajo, gestión de complementos, inspección del tiempo de ejecución de solo lectura y compactación de contexto.



### Cuándo elegirlo



Comience aquí para la codificación, el trabajo con archivos y la investigación diaria. El modo estándar también puede escribir scripts y procesar archivos en lotes. PTC cambia la forma en que se organizan las llamadas a herramientas; no es necesario para tareas por lotes."#,
    ),
    (
        "es",
        "guideStandardUsage",
        r#"### Corregir un error



> Descubra por qué enviar el formulario de búsqueda dos veces hace que los resultados desaparezcan. Arréglalo y ejecuta las pruebas pertinentes. Explique la causa y qué cambió.



Resultado esperado: un cambio de código, los resultados de las pruebas relevantes y una explicación de la causa.



### Organizar notas del proyecto



> Lea las Markdown notas de este proyecto. Resuma las decisiones acordadas y las preguntas abiertas, con enlaces a los archivos fuente.



Resultado esperado: un resumen con referencias que puede comparar con las notas originales."#,
    ),
    (
        "es",
        "guidePtcIntro",
        r#"Elija el modo PTC al iniciar una nueva tarea. Especifique los archivos de entrada, las reglas de procesamiento y el formato de salida. El agente escribe el código."#,
    ),
    (
        "es",
        "guidePtcExplanation",
        r#"### Cómo se llaman las herramientas



PTC significa llamada a herramientas programáticas. En este ajuste preestablecido integrado, el agente usa run_code para escribir un programa TypeScript que llama a herramientas a través de un SDK generado. El programa puede utilizar bucles, condiciones, manejo de errores y llamadas simultáneas cuando corresponda.



### Lo que llega al modelo



Los resultados de la herramienta llegan primero al programa, que puede filtrarlos y combinarlos. El modelo recibe lo que el programa imprime o devuelve; Los resultados de la imagen se adjuntan por separado. Las llamadas a herramientas anidadas aún se registran y permanecen sujetas a los permisos de la herramienta.



### Comparado con el modo Estándar



Ambos modos pueden manejar tareas de codificación y por lotes. El modo estándar expone herramientas individuales directamente; PTC organiza llamadas a herramientas en código. El ajuste preestablecido actual PTC deja deshabilitada la herramienta de flujo de trabajo. La velocidad y el uso de tokens dependen de la tarea y de cómo el programa maneja sus resultados."#,
    ),
    (
        "es",
        "guidePtcUsage",
        r#"### Verifique un conjunto de archivos de configuración



> Verifique todos los JSON archivos en configs/. Enumere los campos obligatorios faltantes y los valores no válidos en el archivo Schema.json. Guarde un CSV con una fila por número. Incluya archivos ilegibles en el informe y siga revisando el resto. Deje los archivos originales sin cambios.



Resultado esperado: un resumen del problema y un informe CSV. El programa puede repetir las mismas comprobaciones, gestionar fallos individuales y recopilar los resultados.



### Resumir registros de errores



> Analizar los archivos de registro en logs/. Agrupe errores por servicio y tipo de error. Muestra los diez grupos más frecuentes y un ejemplo de cada uno. Guarde los recuentos completos en un CSV.



Resultado esperado: los principales grupos de errores y una tabla de recuento completa. Los datos intermedios se pueden agregar en el programa antes de que el resumen llegue al modelo."#,
    ),
    (
        "es",
        "guideMinimalIntro",
        r#"Elija el modo mínimo para una nueva tarea. Para realizar una comparación, mantenga constantes el modelo, los permisos, la entrada y el estado inicial del espacio de trabajo en todas las ejecuciones."#,
    ),
    (
        "es",
        "guideMinimalExplanation",
        r#"### ¿Qué está incluido?



Una herramienta de shell persistente, read_image, y un indicador de sistema fijo. La lectura de imágenes requiere un modelo compatible con imágenes. La historia más antigua se compacta automáticamente bajo la presión del contexto; use /compact mientras el agente esté inactivo para compactarlo manualmente. El ajuste preestablecido integrado no carga las habilidades, la planificación ni el contexto de tiempo de ejecución estándar.



### Cuándo elegirlo



Úselo como base para experimentos y comparaciones. Todavía puede leer archivos y ejecutar scripts mediante comandos de shell, pero ofrece menos formas integradas de gestionar una tarea larga. Menos herramientas no necesariamente lo hace más fácil para un principiante."#,
    ),
    (
        "es",
        "guideMinimalUsage",
        r#"### Comparar el rendimiento en una pequeña corrección de errores



> Ejecute las pruebas para este proyecto, encuentre la causa del error y realice la solución más pequeña. Ejecute las pruebas pertinentes nuevamente e informe el resultado.



Ejecute la misma tarea por separado en los modos Estándar y Mínimo desde el mismo estado inicial. Compare la finalización de tareas, las llamadas a herramientas y los cambios resultantes. El modo mínimo realiza el trabajo a través de comandos de terminal."#,
    ),
    (
        "es",
        "guideCordisIntro",
        r#"Elija el modo Creador para una nueva tarea. Describe la capacidad que deseas, dónde debería aparecer y cómo la verificarás."#,
    ),
    (
        "es",
        "guideCordisExplanation",
        r#"### Lo que puedes crear



El modo Creador se centra en personalizar DSH. Comparte la inspección del tiempo de ejecución de solo lectura y la orientación de dsh-doc con el modo Estándar. El agente puede crear un complemento que agregue una capacidad o interfaz de usuario, o un ajuste preestablecido que combine herramientas e indicaciones para un trabajo en particular.



### Complementos y modos



Un complemento agrega capacidades a DSH, como una herramienta, una conexión de servicio o una entrada de UI. Un modo es un ajuste preestablecido del agente que selecciona herramientas y define cómo trabaja el agente en una tarea. Se puede incluir un complemento en un ajuste preestablecido personalizado.



### Cómo surte efecto el resultado



Pídale al agente que instale y verifique el resultado, no solo que genere el código fuente. Un complemento puede cargarse inmediatamente o requerir un reinicio, dependiendo de lo que cambie. Se selecciona un ajuste preestablecido recién creado al iniciar una nueva tarea."#,
    ),
    (
        "es",
        "guideCordisUsage",
        r#"### Agregar una interfaz de usuario



> Cree un complemento DSH que agregue una entrada de notas del proyecto a la barra lateral. Permítanme explorar los Markdown archivos en este espacio de trabajo y obtener una vista previa de una nota seleccionada. Instálalo y verifica que se abre la página.



Resultado esperado: un complemento instalado con una entrada funcional y una página de vista previa, además de los pasos de activación restantes.



### Agregar una herramienta



> Cree un complemento con una herramienta que lea el informe de prueba de este proyecto y resuma las pruebas fallidas. Regístrelo y verifíquelo con un informe de muestra.



Resultado esperado: un complemento con una herramienta invocable y una llamada de muestra verificada.



### Crear mi propio modo



> Cree un modo de “Revisión de código” basado en el modo Estándar. Haga que priorice posibles errores y pruebe las lagunas, cite rutas y líneas de archivos y pregunte antes de modificar archivos. Guárdelo como un ajuste preestablecido seleccionable.



Resultado esperado: un ajuste preestablecido personalizado para nuevas tareas. Estas instrucciones de revisión guían al agente; La configuración de permisos determina qué acciones puede ejecutar."#,
    ),
    ("es", "builtInGroup", r#"Incorporado"#),
    ("es", "customGroup", r#"personalizado"#),
    (
        "es",
        "sectionIntro",
        r#"Elija las herramientas del agente y cómo funciona. Utilice el modo Estándar para las tareas diarias o el modo Creador para agregar capacidades a DSH."#,
    ),
    (
        "es",
        "seatHint",
        r#"Elija el agente preestablecido para su nueva tarea"#,
    ),
    (
        "es",
        "headerHint",
        r#"El agente preestablecido elegido cuando comenzó esta tarea"#,
    ),
    ("es", "nav", r#"Ajustes preestablecidos del agente"#),
    (
        "es",
        "setDefault",
        r#"Establecer como nueva tarea predeterminada"#,
    ),
    ("es", "view", r#"Ver configuración"#),
    ("es", "presetStandardName", r#"Modo estándar"#),
    (
        "es",
        "presetStandardDescription",
        r#"Trabaje con código, archivos e información. Adecuado para la mayoría de las tareas, con búsqueda, edición, comandos de terminal y otras herramientas disponibles según sea necesario."#,
    ),
    ("es", "presetPtcName", r#"Modo PTC"#),
    (
        "es",
        "presetPtcDescription",
        r#"Incluye todas las capacidades del modo Estándar. Más adecuado para tareas que llaman a herramientas en lotes y luego filtran, organizan, deduplican, cuentan o resumen los resultados."#,
    ),
    ("es", "presetMinimalName", r#"modo mínimo"#),
    (
        "es",
        "presetMinimalDescription",
        r#"El agente utiliza un terminal y lectura de imágenes, con compactación de contexto. Útil para probar y comparar su rendimiento básico."#,
    ),
    ("es", "presetCordisName", r#"Modo creador"#),
    (
        "es",
        "presetCordisDescription",
        r#"Personaliza DSH a través de la conversación. Deje que el agente escriba complementos que agreguen funciones o interfaz de usuario, o combine herramientas e indicaciones para crear su propio modo."#,
    ),
    ("es", "inUse", r#"Nueva tarea predeterminada"#),
    ("es", "noDescription", r#"Sin descripción."#),
    ("es", "brokenBadge", r#"No se pudo cargar"#),
    (
        "es",
        "switchRefused",
        r#"No se pudo cambiar a {name}: {reason}"#,
    ),
    (
        "es",
        "standardUnavailable",
        r#"El modo estándar no está disponible. Restáuralo o elige otro modo disponible."#,
    ),
    ("es", "close", r#"Cerrar"#),
    (
        "es",
        "creatorDraft",
        r#"Deja que el agente me ayude a crear un preset"#,
    ),
    (
        "es",
        "createPlugin",
        r#"Deje que el agente cree un complemento"#,
    ),
    (
        "es",
        "createPluginDescription",
        r#"Ingrese al modo Creador y cree su propio complemento DSH"#,
    ),
    (
        "es",
        "createPluginChecking",
        r#"Comprobando si el modo Creador está disponible"#,
    ),
    (
        "es",
        "createPluginUnavailable",
        r#"Temporalmente no disponible. Vuelve a abrir este menú para volver a intentarlo."#,
    ),
    (
        "es",
        "createPluginMissing",
        r#"El modo creador no está incluido en esta configuración."#,
    ),
    ("fr", "modeExplanation", r#"Détails du mode"#),
    ("fr", "howToUse", r#"Comment utiliser"#),
    ("fr", "guideSections", r#"Sections du guide"#),
    ("fr", "guideExampleTask", r#"Exemple de tâche"#),
    ("fr", "guideCopy", r#"Copier"#),
    ("fr", "guideCopied", r#"Copié"#),
    ("fr", "guideFootnotes", r#"Notes de bas de page"#),
    (
        "fr",
        "guideStandardIntro",
        r#"Choisissez le mode Standard lorsque vous démarrez une nouvelle tâche. Décrivez ce que vous souhaitez accomplir, pointez vers les fichiers pertinents et expliquez comment vérifier le résultat."#,
    ),
    (
        "fr",
        "guideStandardExplanation",
        r#"### Comment ça marche



L'agent appelle directement des outils pour lire et modifier des fichiers, rechercher et exécuter des commandes de terminal. Il comprend les compétences, la planification, les objectifs, les sous-agents, les flux de travail, la gestion des plugins, l'inspection d'exécution en lecture seule et le compactage du contexte.



### Quand le choisir



Commencez ici pour le codage quotidien, le travail sur les fichiers et la recherche. Le mode standard peut également écrire des scripts et traiter des fichiers par lots. PTC modifie la façon dont les appels d'outils sont organisés ; il n'est pas requis pour les tâches par lots."#,
    ),
    (
        "fr",
        "guideStandardUsage",
        r#"### Correction d'un bug



> Découvrez pourquoi le fait de soumettre deux fois le formulaire de recherche fait disparaître les résultats. Corrigez-le et exécutez les tests appropriés. Expliquez la cause et ce qui a changé.



Résultat attendu : un changement de code, les résultats des tests pertinents et une explication de la cause.



### Organiser les notes de projet



> Lisez les Markdown notes de ce projet. Résumez les décisions convenues et les questions ouvertes, avec des liens vers les fichiers sources.



Résultat attendu : un résumé avec des références que vous pouvez vérifier par rapport aux notes originales."#,
    ),
    (
        "fr",
        "guidePtcIntro",
        r#"Choisissez le mode PTC lorsque vous démarrez une nouvelle tâche. Spécifiez les fichiers d'entrée, les règles de traitement et le format de sortie. L'agent écrit le code."#,
    ),
    (
        "fr",
        "guidePtcExplanation",
        r#"### Comment sont appelés les outils



PTC signifie appel d'outil de programmation. Dans ce préréglage intégré, l'agent utilise run_code pour écrire un programme TypeScript qui appelle des outils via un SDK généré. Le programme peut utiliser des boucles, des conditions, une gestion des erreurs et des appels simultanés, le cas échéant.



### Ce qui arrive au modèle



Les résultats des outils parviennent d’abord au programme, qui peut les filtrer et les combiner. Le modèle reçoit ce que le programme imprime ou renvoie ; les résultats des images sont joints séparément. Les appels d'outils imbriqués sont toujours enregistrés et restent soumis aux autorisations de l'outil.



### Par rapport au mode Standard



Les deux modes peuvent gérer les tâches de codage et par lots. Le mode standard expose directement les outils individuels ; PTC organise les appels d'outils dans le code. Le préréglage PTC actuel laisse l’outil de flux de travail désactivé. La vitesse et l'utilisation des jetons dépendent de la tâche et de la manière dont le programme gère ses résultats."#,
    ),
    (
        "fr",
        "guidePtcUsage",
        r#"### Vérifier un ensemble de fichiers de configuration



> Vérifiez tous les JSON fichiers dans configs/. Répertoriez les champs obligatoires manquants et les valeurs non valides par rapport à schema.json. Enregistrez un CSV avec une ligne par numéro. Incluez les fichiers illisibles dans le rapport et continuez à vérifier le reste. Laissez les fichiers originaux inchangés.



Résultat attendu : un résumé du problème et un rapport CSV. Le programme peut répéter les mêmes vérifications, gérer les échecs individuels et collecter les résultats.



### Résumer les journaux d'erreurs



> Analysez les fichiers journaux dans logs/. Regroupez les erreurs par service et type d’erreur. Montrez les dix groupes les plus fréquents et un exemple de chacun. Enregistrez les décomptes complets dans un CSV.



Résultat attendu : les principaux groupes d’erreurs et un tableau de décompte complet. Les données intermédiaires peuvent être agrégées dans le programme avant que le résumé n'atteigne le modèle."#,
    ),
    (
        "fr",
        "guideMinimalIntro",
        r#"Choisissez le mode Minimal pour une nouvelle tâche. À des fins de comparaison, maintenez le modèle, les autorisations, l’entrée et l’état de départ de l’espace de travail constants d’une exécution à l’autre."#,
    ),
    (
        "fr",
        "guideMinimalExplanation",
        r#"### Ce qui est inclus



Un outil shell persistant, read_image et une invite système fixe. La lecture d'images nécessite un modèle compatible avec les images. L’historique plus ancien est automatiquement compacté sous la pression du contexte ; utilisez /compact pendant que l'agent est inactif pour le compacter manuellement. Le préréglage intégré ne charge pas les compétences, la planification ou le contexte d'exécution standard.



### Quand le choisir



Utilisez-le comme base de référence pour des expériences et des comparaisons. Il peut toujours lire des fichiers et exécuter des scripts via des commandes shell, mais offre moins de moyens intégrés pour gérer une tâche longue. Moins d’outils ne facilite pas nécessairement la tâche d’un débutant."#,
    ),
    (
        "fr",
        "guideMinimalUsage",
        r#"### Comparez les performances sur une petite correction de bug



> Exécutez les tests pour ce projet, trouvez la cause de l'échec et effectuez le moindre correctif. Exécutez à nouveau les tests pertinents et rapportez le résultat.



Exécutez la même tâche séparément en modes Standard et Minimal à partir du même état de départ. Comparez l'achèvement des tâches, les appels d'outils et les modifications qui en résultent. Le mode minimal effectue le travail via les commandes du terminal."#,
    ),
    (
        "fr",
        "guideCordisIntro",
        r#"Choisissez le mode Créateur pour une nouvelle tâche. Décrivez la fonctionnalité souhaitée, où elle doit apparaître et comment vous la vérifierez."#,
    ),
    (
        "fr",
        "guideCordisExplanation",
        r#"### Ce que vous pouvez créer



Le mode Créateur se concentre sur la personnalisation de DSH. Il partage l'inspection d'exécution en lecture seule et les conseils de dsh-doc avec le mode Standard. L'agent peut créer un plugin qui ajoute une fonctionnalité ou une interface utilisateur, ou un préréglage combinant des outils et des invites pour une tâche particulière.



### Plugins et modes



Un plug-in ajoute des fonctionnalités à DSH, telles qu'un outil, une connexion à un service ou une entrée d'interface utilisateur. Un mode est un préréglage d'agent qui sélectionne les outils et définit la manière dont l'agent fonctionne dans une tâche. Un plugin peut être inclus dans un préréglage personnalisé.



### Comment le résultat prend effet



Demandez à l'agent d'installer et de vérifier le résultat, pas seulement de générer le code source. Un plugin peut se charger immédiatement ou nécessiter un redémarrage, en fonction de ce qu'il modifie. Un préréglage nouvellement créé est sélectionné lors du démarrage d'une nouvelle tâche."#,
    ),
    (
        "fr",
        "guideCordisUsage",
        r#"### Ajouter une interface utilisateur



> Créez un plugin DSH qui ajoute une entrée de notes de projet à la barre latérale. Permettez-moi de parcourir les Markdown fichiers de cet espace de travail et de prévisualiser une note sélectionnée. Installez-le et vérifiez que la page s'ouvre.



Résultat attendu : un plugin installé avec une page d'entrée et d'aperçu fonctionnelle, ainsi que toutes les étapes d'activation restantes.



### Ajouter un outil



> Créez un plugin avec un outil qui lit le rapport de test de ce projet et résume les tests échoués. Enregistrez-le et vérifiez-le avec un exemple de rapport.



Résultat attendu : un plugin avec un outil appelable et un exemple d'appel vérifié.



### Créer mon propre mode



> Créer un mode « Revue de code » basé sur le mode Standard. Demandez-lui de prioriser les bogues potentiels et de tester les lacunes, de citer les chemins et les lignes des fichiers et de demander avant de modifier les fichiers. Enregistrez-le en tant que préréglage sélectionnable.



Résultat attendu : un préréglage personnalisé pour les nouvelles tâches. Ces instructions de révision guident l'agent ; les paramètres d'autorisation déterminent les actions qu'il peut exécuter."#,
    ),
    ("fr", "builtInGroup", r#"Intégré"#),
    ("fr", "customGroup", r#"Personnalisé"#),
    (
        "fr",
        "sectionIntro",
        r#"Choisissez les outils de l’agent et son fonctionnement. Utilisez le mode Standard pour les tâches quotidiennes ou le mode Créateur pour ajouter des fonctionnalités à DSH."#,
    ),
    (
        "fr",
        "seatHint",
        r#"Choisissez le préréglage d'agent pour votre nouvelle tâche"#,
    ),
    (
        "fr",
        "headerHint",
        r#"Le préréglage d'agent choisi au démarrage de cette tâche"#,
    ),
    ("fr", "nav", r#"Préréglages d'agent"#),
    (
        "fr",
        "setDefault",
        r#"Définir comme nouvelle tâche par défaut"#,
    ),
    ("fr", "view", r#"Afficher la configuration"#),
    ("fr", "presetStandardName", r#"Mode standard"#),
    (
        "fr",
        "presetStandardDescription",
        r#"Travaillez avec du code, des fichiers et des informations. Convient à la plupart des tâches, avec recherche, édition, commandes de terminal et autres outils disponibles selon les besoins."#,
    ),
    ("fr", "presetPtcName", r#"Mode PTC"#),
    (
        "fr",
        "presetPtcDescription",
        r#"Inclut toutes les fonctionnalités du mode Standard. Mieux adapté aux tâches qui appellent des outils par lots, puis filtrent, organisent, dédupliquent, comptent ou résument les résultats."#,
    ),
    ("fr", "presetMinimalName", r#"Mode minimal"#),
    (
        "fr",
        "presetMinimalDescription",
        r#"L'agent utilise un terminal et une lecture d'image, avec compactage du contexte. Utile pour tester et comparer ses performances de base."#,
    ),
    ("fr", "presetCordisName", r#"Mode Créateur"#),
    (
        "fr",
        "presetCordisDescription",
        r#"Personnalisez DSH via la conversation. Laissez l'agent écrire des plugins qui ajoutent des fonctionnalités ou une interface utilisateur, ou combinez des outils et des invites pour créer votre propre mode."#,
    ),
    ("fr", "inUse", r#"Nouvelle tâche par défaut"#),
    ("fr", "noDescription", r#"Aucune description."#),
    ("fr", "brokenBadge", r#"Échec du chargement"#),
    (
        "fr",
        "switchRefused",
        r#"Impossible de passer à {name} : {reason}"#,
    ),
    (
        "fr",
        "standardUnavailable",
        r#"Le mode standard n'est pas disponible. Restaurez-le ou choisissez un autre mode disponible."#,
    ),
    ("fr", "close", r#"Fermer"#),
    (
        "fr",
        "creatorDraft",
        r#"Laissez l'agent m'aider à créer un préréglage"#,
    ),
    ("fr", "createPlugin", r#"Laissez l'agent créer un plugin"#),
    (
        "fr",
        "createPluginDescription",
        r#"Entrez en mode Créateur et créez votre propre plugin DSH"#,
    ),
    (
        "fr",
        "createPluginChecking",
        r#"Vérifier si le mode Créateur est disponible"#,
    ),
    (
        "fr",
        "createPluginUnavailable",
        r#"Temporairement indisponible. Rouvrez ce menu pour réessayer"#,
    ),
    (
        "fr",
        "createPluginMissing",
        r#"Le mode Créateur n'est pas inclus dans cette configuration"#,
    ),
    ("de", "modeExplanation", r#"Modusdetails"#),
    ("de", "howToUse", r#"Wie zu verwenden"#),
    ("de", "guideSections", r#"Leitfadenabschnitte"#),
    ("de", "guideExampleTask", r#"Beispielaufgabe"#),
    ("de", "guideCopy", r#"Kopieren"#),
    ("de", "guideCopied", r#"Kopiert"#),
    ("de", "guideFootnotes", r#"Fußnoten"#),
    (
        "de",
        "guideStandardIntro",
        r#"Wählen Sie den Standardmodus, wenn Sie eine neue Aufgabe starten. Beschreiben Sie, was Sie erreichen möchten, zeigen Sie auf die relevanten Dateien und erklären Sie, wie Sie das Ergebnis überprüfen können."#,
    ),
    (
        "de",
        "guideStandardExplanation",
        r#"### Wie es funktioniert



Der Agent ruft Tools direkt auf, um Dateien zu lesen und zu bearbeiten, zu suchen und Terminalbefehle auszuführen. Es umfasst Fähigkeiten, Planung, Ziele, Subagenten, Arbeitsabläufe, Plugin-Verwaltung, schreibgeschützte Laufzeitprüfung und Kontextkomprimierung.



### Wann man es wählt



Beginnen Sie hier mit alltäglicher Codierung, Dateiarbeit und Recherche. Im Standardmodus können auch Skripts geschrieben und Dateien stapelweise verarbeitet werden. PTC ändert die Organisation von Toolaufrufen; Für Batch-Aufgaben ist es nicht erforderlich."#,
    ),
    (
        "de",
        "guideStandardUsage",
        r#"### Einen Fehler beheben



> Finden Sie heraus, warum das zweimalige Absenden des Suchformulars dazu führt, dass die Ergebnisse verschwinden. Beheben Sie das Problem und führen Sie die entsprechenden Tests durch. Erklären Sie die Ursache und was sich geändert hat.



Erwartete Ausgabe: eine Codeänderung, die relevanten Testergebnisse und eine Erklärung der Ursache.



### Projektnotizen organisieren



> Lesen Sie die Markdown-Hinweise in diesem Projekt. Fassen Sie die vereinbarten Entscheidungen und offenen Fragen zusammen, mit Links zu den Quelldateien.



Erwartete Ausgabe: eine Zusammenfassung mit Referenzen, die Sie mit den Originalnotizen vergleichen können."#,
    ),
    (
        "de",
        "guidePtcIntro",
        r#"Wählen Sie den Modus PTC, wenn Sie eine neue Aufgabe starten. Geben Sie die Eingabedateien, Verarbeitungsregeln und das Ausgabeformat an. Der Agent schreibt den Code."#,
    ),
    (
        "de",
        "guidePtcExplanation",
        r#"### Wie Werkzeuge heißen



PTC bedeutet Programmatic Tool Calling. In dieser integrierten Voreinstellung verwendet der Agent run_code, um ein TypeScript-Programm zu schreiben, das Tools über ein generiertes SDK aufruft. Das Programm kann gegebenenfalls Schleifen, Bedingungen, Fehlerbehandlung und gleichzeitige Aufrufe verwenden.



### Was das Modell erreicht



Werkzeugergebnisse gelangen zunächst in das Programm, das diese filtern und kombinieren kann. Das Modell empfängt, was das Programm ausgibt oder zurückgibt; Bildergebnisse sind separat beigefügt. Verschachtelte Werkzeugaufrufe werden weiterhin aufgezeichnet und unterliegen weiterhin den Werkzeugberechtigungen.



### Im Vergleich zum Standardmodus



Beide Modi können Codierungs- und Batch-Aufgaben bewältigen. Im Standardmodus werden einzelne Tools direkt verfügbar gemacht. PTC organisiert Toolaufrufe im Code. Die aktuelle Voreinstellung PTC lässt das Workflow-Tool deaktiviert. Geschwindigkeit und Token-Nutzung hängen von der Aufgabe ab und davon, wie das Programm mit seinen Ergebnissen umgeht."#,
    ),
    (
        "de",
        "guidePtcUsage",
        r#"### Überprüfen Sie eine Reihe von Konfigurationsdateien



> Überprüfen Sie alle JSON Dateien in configs/. Fehlende Pflichtfelder und ungültige Werte für schema.json auflisten. Speichern Sie eine CSV-Datei mit einer Zeile pro Ausgabe. Fügen Sie unleserliche Dateien in den Bericht ein und überprüfen Sie den Rest weiter. Lassen Sie die Originaldateien unverändert.



Erwartete Ausgabe: eine Problemzusammenfassung und ein CSV-Bericht. Das Programm kann dieselben Prüfungen wiederholen, einzelne Fehler behandeln und die Ergebnisse sammeln.



### Fehlerprotokolle zusammenfassen



> Analysieren Sie die Protokolldateien in logs/. Gruppieren Sie Fehler nach Dienst und Fehlertyp. Zeigen Sie die zehn häufigsten Gruppen und jeweils ein Beispiel. Speichern Sie die vollständigen Zählungen in einer CSV-Datei.



Erwartete Ausgabe: die Top-Fehlergruppen und eine vollständige Zähltabelle. Zwischendaten können im Programm aggregiert werden, bevor die Zusammenfassung das Modell erreicht."#,
    ),
    (
        "de",
        "guideMinimalIntro",
        r#"Wählen Sie den Minimalmodus für eine neue Aufgabe. Halten Sie für einen Vergleich das Modell, die Berechtigungen, die Eingabe und den Status des Startarbeitsbereichs über alle Ausführungen hinweg konstant."#,
    ),
    (
        "de",
        "guideMinimalExplanation",
        r#"### Was ist enthalten



Ein persistentes Shell-Tool, read_image, und eine feste Systemeingabeaufforderung. Das Lesen von Bildern erfordert ein bildfähiges Modell. Der ältere Verlauf wird unter Kontextdruck automatisch komprimiert; Verwenden Sie /compact, während der Agent inaktiv ist, um ihn manuell zu komprimieren. Die integrierte Voreinstellung lädt weder Skills, Planung noch den Standardlaufzeitkontext.



### Wann man es wählt



Verwenden Sie es als Grundlage für Experimente und Vergleiche. Es kann weiterhin Dateien lesen und Skripte über Shell-Befehle ausführen, bietet jedoch weniger integrierte Möglichkeiten zur Verwaltung einer langen Aufgabe. Weniger Werkzeuge machen es einem Anfänger nicht unbedingt einfacher."#,
    ),
    (
        "de",
        "guideMinimalUsage",
        r#"### Vergleichen Sie die Leistung mit einer kleinen Fehlerbehebung



> Führen Sie die Tests für dieses Projekt durch, finden Sie die Fehlerursache und nehmen Sie die kleinste Lösung vor. Führen Sie die entsprechenden Tests erneut durch und melden Sie das Ergebnis.



Führen Sie dieselbe Aufgabe separat im Standard- und Minimalmodus aus, und zwar im selben Startzustand. Vergleichen Sie die Aufgabenerledigung, Werkzeugaufrufe und die daraus resultierenden Änderungen. Der Minimalmodus führt die Arbeit über Terminalbefehle aus."#,
    ),
    (
        "de",
        "guideCordisIntro",
        r#"Wählen Sie den Erstellermodus für eine neue Aufgabe. Beschreiben Sie die gewünschte Funktion, wo sie angezeigt werden soll und wie Sie sie überprüfen."#,
    ),
    (
        "de",
        "guideCordisExplanation",
        r#"### Was Sie erstellen können



Der Erstellermodus konzentriert sich auf die Anpassung von DSH. Er bietet dieselbe schreibgeschützte Laufzeitprüfung und dieselben dsh-doc-Anleitungen wie der Standardmodus. Der Agent kann ein Plugin erstellen, das eine Funktion oder Benutzeroberfläche hinzufügt, oder eine Voreinstellung, die Tools und Eingabeaufforderungen für einen bestimmten Job kombiniert.



### Plugins und Modi



Ein Plugin fügt DSH Funktionen hinzu, beispielsweise ein Tool, eine Dienstverbindung oder einen UI-Eintrag. Ein Modus ist eine Agentenvoreinstellung, die Tools auswählt und definiert, wie der Agent in einer Aufgabe arbeitet. Ein Plugin kann in eine benutzerdefinierte Voreinstellung eingebunden werden.



### Wie das Ergebnis wirksam wird



Bitten Sie den Agenten, das Ergebnis zu installieren und zu überprüfen und nicht nur Quellcode zu generieren. Abhängig von den Änderungen kann ein Plugin sofort geladen werden oder einen Neustart erfordern. Beim Starten einer neuen Aufgabe wird eine neu erstellte Voreinstellung ausgewählt."#,
    ),
    (
        "de",
        "guideCordisUsage",
        r#"### Fügen Sie eine Benutzeroberfläche hinzu



> Erstellen Sie ein DSH-Plugin, das der Seitenleiste einen Eintrag für Projektnotizen hinzufügt. Lassen Sie mich die Markdown Dateien in diesem Arbeitsbereich durchsuchen und eine Vorschau einer ausgewählten Notiz anzeigen. Installieren Sie es und stellen Sie sicher, dass die Seite geöffnet wird.



Erwartete Ausgabe: ein installiertes Plugin mit einer funktionierenden Einstiegs- und Vorschauseite sowie allen verbleibenden Aktivierungsschritten.



### Ein Werkzeug hinzufügen



> Erstellen Sie ein Plugin mit einem Tool, das den Testbericht dieses Projekts liest und die fehlgeschlagenen Tests zusammenfasst. Registrieren Sie es und überprüfen Sie es anhand eines Beispielberichts.



Erwartete Ausgabe: ein Plugin mit einem aufrufbaren Tool und einem verifizierten Beispielaufruf.



### Erstelle meinen eigenen Modus



> Erstellen Sie einen „Code Review“-Modus basierend auf dem Standardmodus. Lassen Sie potenzielle Fehler priorisieren und Lücken testen, geben Sie Dateipfade und -zeilen an und fragen Sie nach, bevor Sie Dateien ändern. Speichern Sie es als auswählbare Voreinstellung.



Erwartete Ausgabe: eine benutzerdefinierte Voreinstellung für neue Aufgaben. Diese Überprüfungsanweisungen leiten den Agenten; Berechtigungseinstellungen bestimmen, welche Aktionen ausgeführt werden können."#,
    ),
    ("de", "builtInGroup", r#"Eingebaut"#),
    ("de", "customGroup", r#"Benutzerdefiniert"#),
    (
        "de",
        "sectionIntro",
        r#"Wählen Sie die Tools des Agenten und deren Funktionsweise aus. Verwenden Sie den Standardmodus für alltägliche Aufgaben oder den Creator-Modus, um DSH Funktionen hinzuzufügen."#,
    ),
    (
        "de",
        "seatHint",
        r#"Wählen Sie die Agentenvoreinstellung für Ihre neue Aufgabe"#,
    ),
    (
        "de",
        "headerHint",
        r#"Die Agentenvoreinstellung, die beim Start dieser Aufgabe ausgewählt wurde"#,
    ),
    ("de", "nav", r#"Agentenvoreinstellungen"#),
    (
        "de",
        "setDefault",
        r#"Als Standard für neue Aufgabe festlegen"#,
    ),
    ("de", "view", r#"Konfiguration anzeigen"#),
    ("de", "presetStandardName", r#"Standardmodus"#),
    (
        "de",
        "presetStandardDescription",
        r#"Arbeiten Sie mit Code, Dateien und Informationen. Geeignet für die meisten Aufgaben, da bei Bedarf Suche, Bearbeitung, Terminalbefehle und andere Tools verfügbar sind."#,
    ),
    ("de", "presetPtcName", r#"PTC-Modus"#),
    (
        "de",
        "presetPtcDescription",
        r#"Beinhaltet alle Funktionen des Standardmodus. Besser geeignet für Aufgaben, bei denen Tools stapelweise aufgerufen und die Ergebnisse dann gefiltert, organisiert, dedupliziert, gezählt oder zusammengefasst werden."#,
    ),
    ("de", "presetMinimalName", r#"Minimalmodus"#),
    (
        "de",
        "presetMinimalDescription",
        r#"Der Agent verwendet ein Terminal und das Lesen von Bildern mit Kontextkomprimierung. Nützlich zum Testen und Vergleichen der Grundleistung."#,
    ),
    ("de", "presetCordisName", r#"Erstellermodus"#),
    (
        "de",
        "presetCordisDescription",
        r#"Passen Sie DSH durch Gespräche an. Lassen Sie den Agenten Plugins schreiben, die Funktionen oder Benutzeroberflächen hinzufügen, oder kombinieren Sie Tools und Eingabeaufforderungen, um Ihren eigenen Modus zu erstellen."#,
    ),
    ("de", "inUse", r#"Neuer Aufgabenstandard"#),
    ("de", "noDescription", r#"Keine Beschreibung."#),
    ("de", "brokenBadge", r#"Laden fehlgeschlagen"#),
    (
        "de",
        "switchRefused",
        r#"Konnte nicht zu {name} wechseln: {reason}"#,
    ),
    (
        "de",
        "standardUnavailable",
        r#"Der Standardmodus ist nicht verfügbar. Stellen Sie es wieder her oder wählen Sie einen anderen verfügbaren Modus."#,
    ),
    ("de", "close", r#"Schließen"#),
    (
        "de",
        "creatorDraft",
        r#"Lassen Sie sich vom Agenten beim Erstellen einer Voreinstellung helfen"#,
    ),
    (
        "de",
        "createPlugin",
        r#"Lassen Sie den Agenten ein Plugin erstellen"#,
    ),
    (
        "de",
        "createPluginDescription",
        r#"Wechseln Sie in den Erstellermodus und erstellen Sie Ihr eigenes DSH-Plugin"#,
    ),
    (
        "de",
        "createPluginChecking",
        r#"Prüfen, ob der Creator-Modus verfügbar ist"#,
    ),
    (
        "de",
        "createPluginUnavailable",
        r#"Vorübergehend nicht verfügbar. Öffnen Sie dieses Menü erneut, um es erneut zu versuchen"#,
    ),
    (
        "de",
        "createPluginMissing",
        r#"Der Creator-Modus ist in dieser Konfiguration nicht enthalten"#,
    ),
    ("ru", "modeExplanation", r#"Подробности режима"#),
    ("ru", "howToUse", r#"Как использовать"#),
    ("ru", "guideSections", r#"Разделы руководства"#),
    ("ru", "guideExampleTask", r#"Пример задачи"#),
    ("ru", "guideCopy", r#"Копировать"#),
    ("ru", "guideCopied", r#"Скопировано"#),
    ("ru", "guideFootnotes", r#"Сноски"#),
    (
        "ru",
        "guideStandardIntro",
        r#"Выбирайте стандартный режим при запуске новой задачи. Опишите, чего вы хотите добиться, укажите соответствующие файлы и объясните, как проверить результат."#,
    ),
    (
        "ru",
        "guideStandardExplanation",
        r#"### Как это работает



Агент напрямую вызывает инструменты для чтения и редактирования файлов, поиска и выполнения команд терминала. Он включает в себя навыки, планирование, цели, субагенты, рабочие процессы, управление плагинами, проверку во время выполнения только для чтения и сжатие контекста.



### Когда это выбирать



Начните здесь ежедневное программирование, работу с файлами и исследования. Стандартный режим также позволяет писать сценарии и обрабатывать файлы в пакетном режиме. PTC изменяет организацию вызовов инструментов; для пакетных задач это не требуется."#,
    ),
    (
        "ru",
        "guideStandardUsage",
        r#"### Исправить ошибку



> Узнайте, почему при двойной отправке формы поиска результаты исчезают. Исправьте это и запустите соответствующие тесты. Объясните причину и что изменилось.



Ожидаемый результат: изменение кода, соответствующие результаты испытаний и объяснение причины.



### Организация заметок по проекту



> Прочтите примечания Markdown в этом проекте. Кратко изложите согласованные решения и открытые вопросы со ссылками на исходные файлы.



Ожидаемый результат: резюме со ссылками, которые вы можете сверить с исходными заметками."#,
    ),
    (
        "ru",
        "guidePtcIntro",
        r#"Выберите режим PTC при запуске новой задачи. Укажите входные файлы, правила обработки и выходной формат. Агент пишет код."#,
    ),
    (
        "ru",
        "guidePtcExplanation",
        r#"### Как называются инструменты



PTC означает программный вызов инструмента. В этой встроенной настройке агент использует run_code для написания программы TypeScript, которая вызывает инструменты через сгенерированный SDK. Программа может использовать циклы, условия, обработку ошибок и параллельные вызовы, где это необходимо.



### Что достигает модели



Результаты инструмента сначала поступают в программу, которая может их фильтровать и комбинировать. Модель получает то, что программа печатает или возвращает; Результаты изображения прилагаются отдельно. Вызовы вложенных инструментов по-прежнему записываются, и для них действуют разрешения инструмента.



### По сравнению со стандартным режимом



Оба режима могут выполнять кодирование и пакетные задачи. Стандартный режим напрямую предоставляет доступ к отдельным инструментам; PTC организует вызовы инструментов в коде. Текущая предустановка PTC оставляет инструмент рабочего процесса отключенным. Скорость и использование токенов зависят от задачи и того, как программа обрабатывает ее результаты."#,
    ),
    (
        "ru",
        "guidePtcUsage",
        r#"### Проверка набора файлов конфигурации



> Проверьте все файлы JSON в configs/. Перечислите отсутствующие обязательные поля и недопустимые значения в файле Schema.json. Сохраните CSV-файл с одной строкой на каждую проблему. Включите в отчет нечитаемые файлы и продолжайте проверять остальные. Оставьте исходные файлы без изменений.



Ожидаемый результат: краткое описание проблемы и отчет в формате CSV. Программа может повторять одни и те же проверки, обрабатывать отдельные сбои и собирать результаты.



### Обобщение журналов ошибок



> Проанализируйте файлы журналов в logs/. Группируйте ошибки по сервису и типу ошибки. Покажите десять наиболее часто встречающихся групп и по одному примеру из каждой. Сохраните полные данные в формате CSV.



Ожидаемый результат: основные группы ошибок и полная таблица подсчета. Промежуточные данные могут быть агрегированы в программе до того, как сводка достигнет модели."#,
    ),
    (
        "ru",
        "guideMinimalIntro",
        r#"Выберите минимальный режим для новой задачи. Для сравнения сохраняйте постоянство модели, разрешений, входных данных и состояния начальной рабочей области во всех запусках."#,
    ),
    (
        "ru",
        "guideMinimalExplanation",
        r#"### Что включено



Один постоянный инструмент оболочки read_image и фиксированное системное приглашение. Для чтения изображений требуется модель с поддержкой изображений. Старая история автоматически сжимается под давлением контекста; используйте /compact, пока агент простаивает, чтобы сжать его вручную. Встроенная предустановка не загружает навыки, планирование или стандартный контекст времени выполнения.



### Когда это выбирать



Используйте его как основу для экспериментов и сравнений. Он по-прежнему может читать файлы и выполнять сценарии с помощью команд оболочки, но предлагает меньше встроенных способов управления длительными задачами. Меньшее количество инструментов не обязательно облегчает работу новичку."#,
    ),
    (
        "ru",
        "guideMinimalUsage",
        r#"### Сравните производительность с исправлением небольшой ошибки



> Запустите тесты для этого проекта, найдите причину сбоя и внесите минимальные исправления. Запустите соответствующие тесты еще раз и сообщите о результате.



Запустите одну и ту же задачу отдельно в стандартном и минимальном режимах из одного и того же начального состояния. Сравните выполнение задач, вызовы инструментов и результирующие изменения. Минимальный режим выполняет работу посредством команд терминала."#,
    ),
    (
        "ru",
        "guideCordisIntro",
        r#"Выберите режим «Создатель» для новой задачи. Опишите желаемую возможность, где она должна появиться и как вы ее проверите."#,
    ),
    (
        "ru",
        "guideCordisExplanation",
        r#"### Что вы можете создать



Режим Creator предназначен для настройки DSH. Он предоставляет ту же проверку во время выполнения только для чтения и те же рекомендации dsh-doc, что и стандартный режим. Агент может создать плагин, добавляющий возможности или пользовательский интерфейс, или предустановку, объединяющую инструменты и подсказки для конкретной работы.



### Плагины и режимы



Плагин добавляет к DSH возможности, такие как инструмент, подключение к службе или запись пользовательского интерфейса. Режим — это предустановка агента, которая выбирает инструменты и определяет, как агент работает над задачей. Плагин может быть включен в пользовательский пресет.



### Как результат вступает в силу



Попросите агента установить и проверить результат, а не просто генерировать исходный код. Плагин может загрузиться немедленно или потребовать перезагрузки, в зависимости от того, что он меняет. Вновь созданный пресет выбирается при запуске новой задачи."#,
    ),
    (
        "ru",
        "guideCordisUsage",
        r#"### Добавьте пользовательский интерфейс



> Создайте плагин DSH, который добавляет запись примечаний к проекту на боковую панель. Позвольте мне просмотреть файлы Markdown в этом рабочем пространстве и просмотреть выбранную заметку. Установите его и убедитесь, что страница открывается.



Ожидаемый результат: установленный плагин с работающей страницей входа и предварительного просмотра, а также все оставшиеся шаги активации.



### Добавить инструмент



> Создайте плагин с инструментом, который читает отчет об испытаниях этого проекта и суммирует неудачные тесты. Зарегистрируйте его и проверьте с помощью образца отчета.



Ожидаемый результат: плагин с вызываемым инструментом и проверенным примером вызова.



### Создать свой режим



> Создайте режим «Проверка кода» на основе стандартного режима. Попросите его определить приоритетность потенциальных ошибок и проверить пробелы, указать пути и строки к файлам и спросить, прежде чем изменять файлы. Сохраните его как выбираемую предустановку.



Ожидаемый результат: индивидуальная настройка для новых задач. Эти инструкции по проверке помогут агенту; настройки разрешений определяют, какие действия он может выполнять."#,
    ),
    ("ru", "builtInGroup", r#"Встроенный"#),
    ("ru", "customGroup", r#"Пользовательский"#),
    (
        "ru",
        "sectionIntro",
        r#"Выбирайте инструменты агента и то, как они работают. Используйте стандартный режим для повседневных задач или режим Creator, чтобы расширить возможности DSH."#,
    ),
    (
        "ru",
        "seatHint",
        r#"Выберите предустановку агента для вашей новой задачи"#,
    ),
    (
        "ru",
        "headerHint",
        r#"Предварительная настройка агента, выбранная при запуске этой задачи"#,
    ),
    ("ru", "nav", r#"Настройки агента"#),
    (
        "ru",
        "setDefault",
        r#"Установить в качестве новой задачи по умолчанию"#,
    ),
    ("ru", "view", r#"Посмотреть конфигурацию"#),
    ("ru", "presetStandardName", r#"Стандартный режим"#),
    (
        "ru",
        "presetStandardDescription",
        r#"Работайте с кодом, файлами и информацией. Подходит для большинства задач, с поиском, редактированием, командами терминала и другими инструментами, доступными по мере необходимости."#,
    ),
    ("ru", "presetPtcName", r#"Режим PTC"#),
    (
        "ru",
        "presetPtcDescription",
        r#"Включает все возможности стандартного режима. Лучше подходит для задач, которые вызывают инструменты в пакетном режиме, а затем фильтруют, организуют, дедуплицируют, подсчитывают или суммируют результаты."#,
    ),
    ("ru", "presetMinimalName", r#"Минимальный режим"#),
    (
        "ru",
        "presetMinimalDescription",
        r#"Агент использует терминал и чтение изображений со сжатием контекста. Полезно для тестирования и сравнения его базовой производительности."#,
    ),
    ("ru", "presetCordisName", r#"Режим автора"#),
    (
        "ru",
        "presetCordisDescription",
        r#"Настройте DSH через разговор. Позвольте агенту писать плагины, которые добавляют функции или пользовательский интерфейс, или комбинируйте инструменты и подсказки для создания собственного режима."#,
    ),
    ("ru", "inUse", r#"Новая задача по умолчанию"#),
    ("ru", "noDescription", r#"Нет описания."#),
    ("ru", "brokenBadge", r#"Не удалось загрузить"#),
    (
        "ru",
        "switchRefused",
        r#"Не удалось переключиться на {name}: {reason}"#,
    ),
    (
        "ru",
        "standardUnavailable",
        r#"Стандартный режим недоступен. Восстановите его или выберите другой доступный режим."#,
    ),
    ("ru", "close", r#"Закрыть"#),
    (
        "ru",
        "creatorDraft",
        r#"Позвольте агенту помочь мне создать пресет"#,
    ),
    ("ru", "createPlugin", r#"Позвольте агенту создать плагин"#),
    (
        "ru",
        "createPluginDescription",
        r#"Войдите в режим Creator и создайте свой собственный плагин DSH."#,
    ),
    (
        "ru",
        "createPluginChecking",
        r#"Проверка доступности режима Creator"#,
    ),
    (
        "ru",
        "createPluginUnavailable",
        r#"Временно недоступен. Откройте это меню еще раз, чтобы повторить попытку."#,
    ),
    (
        "ru",
        "createPluginMissing",
        r#"Режим Creator не включен в эту конфигурацию."#,
    ),
    ("pt", "modeExplanation", r#"Detalhes do modo"#),
    ("pt", "howToUse", r#"Como usar"#),
    ("pt", "guideSections", r#"Seções do guia"#),
    ("pt", "guideExampleTask", r#"Tarefa de exemplo"#),
    ("pt", "guideCopy", r#"Copiar"#),
    ("pt", "guideCopied", r#"Copiado"#),
    ("pt", "guideFootnotes", r#"Notas de rodapé"#),
    (
        "pt",
        "guideStandardIntro",
        r#"Escolha o modo Padrão ao iniciar uma nova tarefa. Descreva o que você deseja realizar, indique os arquivos relevantes e explique como verificar o resultado."#,
    ),
    (
        "pt",
        "guideStandardExplanation",
        r#"### Como funciona



O agente chama ferramentas diretamente para ler e editar arquivos, pesquisar e executar comandos de terminal. Inclui habilidades, planejamento, metas, subagentes, fluxos de trabalho, gerenciamento de plugins, inspeção de tempo de execução somente leitura e compactação de contexto.



### Quando escolher



Comece aqui para codificação diária, trabalho de arquivo e pesquisa. O modo padrão também pode escrever scripts e processar arquivos em lotes. PTC altera a forma como as chamadas de ferramenta são organizadas; não é necessário para tarefas em lote."#,
    ),
    (
        "pt",
        "guideStandardUsage",
        r#"### Corrigir um bug



> Descubra por que enviar o formulário de pesquisa duas vezes faz com que os resultados desapareçam. Corrija-o e execute os testes relevantes. Explique a causa e o que mudou.



Resultado esperado: uma alteração de código, os resultados de teste relevantes e uma explicação da causa.



### Organize notas do projeto



> Leia as Markdown notas deste projeto. Resuma as decisões acordadas e as questões abertas, com links para os arquivos originais.



Resultado esperado: um resumo com referências que você pode comparar com as notas originais."#,
    ),
    (
        "pt",
        "guidePtcIntro",
        r#"Escolha o modo PTC ao iniciar uma nova tarefa. Especifique os arquivos de entrada, regras de processamento e formato de saída. O agente escreve o código."#,
    ),
    (
        "pt",
        "guidePtcExplanation",
        r#"### Como as ferramentas são chamadas



PTC significa chamada de ferramenta programática. Nesta predefinição integrada, o agente usa run_code para escrever um programa TypeScript que chama ferramentas por meio de um SDK gerado. O programa pode usar loops, condições, tratamento de erros e chamadas simultâneas quando apropriado.



### O que chega ao modelo



Os resultados da ferramenta chegam primeiro ao programa, que pode filtrá-los e combiná-los. O modelo recebe o que o programa imprime ou retorna; os resultados da imagem são anexados separadamente. As chamadas de ferramentas aninhadas ainda são gravadas e permanecem sujeitas às permissões da ferramenta.



### Comparado com o modo Padrão



Ambos os modos podem lidar com tarefas de codificação e em lote. O modo padrão expõe ferramentas individuais diretamente; PTC organiza chamadas de ferramentas em código. A predefinição PTC atual deixa a ferramenta de fluxo de trabalho desativada. A velocidade e o uso do token dependem da tarefa e de como o programa lida com seus resultados."#,
    ),
    (
        "pt",
        "guidePtcUsage",
        r#"### Verifique um conjunto de arquivos de configuração



> Verifique todos os arquivos JSON em configs/. Liste os campos obrigatórios ausentes e os valores inválidos em relação ao schema.json. Salve um CSV com uma linha por problema. Inclua arquivos ilegíveis no relatório e continue verificando o restante. Deixe os arquivos originais inalterados.



Resultado esperado: um resumo do problema e um relatório CSV. O programa pode repetir as mesmas verificações, tratar falhas individuais e coletar os resultados.



### Resumir logs de erros



> Analise os arquivos de log em logs/. Agrupe erros por serviço e tipo de erro. Mostre os dez grupos mais frequentes e um exemplo de cada. Salve as contagens completas em um CSV.



Resultado esperado: os principais grupos de erros e uma tabela de contagem completa. Os dados intermediários podem ser agregados no programa antes que o resumo chegue ao modelo."#,
    ),
    (
        "pt",
        "guideMinimalIntro",
        r#"Escolha o modo Mínimo para uma nova tarefa. Para uma comparação, mantenha o modelo, as permissões, a entrada e o estado inicial do espaço de trabalho constantes em todas as execuções."#,
    ),
    (
        "pt",
        "guideMinimalExplanation",
        r#"### O que está incluído



Uma ferramenta de shell persistente, read_image, e um prompt de sistema fixo. A leitura de imagens requer um modelo com capacidade de imagem. O histórico mais antigo é compactado automaticamente sob pressão do contexto; use /compact enquanto o agente estiver ocioso para compactá-lo manualmente. A predefinição integrada não carrega habilidades, planejamento ou contexto de tempo de execução padrão.



### Quando escolher



Use-o como base para experimentos e comparações. Ele ainda pode ler arquivos e executar scripts por meio de comandos shell, mas oferece menos maneiras integradas de gerenciar uma tarefa longa. Menos ferramentas não torna necessariamente mais fácil para um iniciante."#,
    ),
    (
        "pt",
        "guideMinimalUsage",
        r#"### Compare o desempenho em uma pequena correção de bug



> Execute os testes para este projeto, encontre a causa da falha e faça a menor correção. Execute os testes relevantes novamente e relate o resultado.



Execute a mesma tarefa separadamente nos modos Padrão e Mínimo a partir do mesmo estado inicial. Compare a conclusão da tarefa, as chamadas de ferramentas e as alterações resultantes. O modo mínimo executa o trabalho por meio de comandos de terminal."#,
    ),
    (
        "pt",
        "guideCordisIntro",
        r#"Escolha o modo Criador para uma nova tarefa. Descreva o recurso desejado, onde ele deve aparecer e como você o verificará."#,
    ),
    (
        "pt",
        "guideCordisExplanation",
        r#"### O que você pode criar



O modo Criador se concentra na personalização do DSH. Ele compartilha a inspeção de tempo de execução somente leitura e a orientação do dsh-doc com o modo Padrão. O agente pode criar um plug-in que adicione um recurso ou UI, ou uma predefinição que combine ferramentas e prompts para um trabalho específico.



### Plug-ins e modos



Um plug-in adiciona recursos a DSH, como uma ferramenta, uma conexão de serviço ou uma entrada de IU. Um modo é uma predefinição de agente que seleciona ferramentas e define como o agente trabalha em uma tarefa. Um plugin pode ser incluído em uma predefinição personalizada.



### Como o resultado entra em vigor



Peça ao agente para instalar e verificar o resultado, não apenas gerar o código-fonte. Um plug-in pode carregar imediatamente ou exigir uma reinicialização, dependendo do que for alterado. Uma predefinição recém-criada é selecionada ao iniciar uma nova tarefa."#,
    ),
    (
        "pt",
        "guideCordisUsage",
        r#"### Adicionar uma IU



> Crie um plug-in DSH que adicione uma entrada de notas do projeto à barra lateral. Deixe-me navegar pelos arquivos Markdown nesta área de trabalho e visualizar uma nota selecionada. Instale-o e verifique se a página abre.



Resultado esperado: um plug-in instalado com uma entrada funcional e uma página de visualização, além de quaisquer etapas de ativação restantes.



### Adicionar uma ferramenta



> Crie um plugin com uma ferramenta que leia o relatório de teste deste projeto e resuma os testes que falharam. Registre-o e verifique-o com um relatório de amostra.



Resultado esperado: um plugin com uma ferramenta que pode ser chamada e uma chamada de amostra verificada.



### Crie meu próprio modo



> Crie um modo “Revisão de código” baseado no modo Padrão. Faça com que ele priorize possíveis bugs e teste lacunas, cite caminhos e linhas de arquivos e pergunte antes de modificar arquivos. Salve-o como uma predefinição selecionável.



Resultado esperado: uma predefinição personalizada para novas tarefas. Estas instruções de revisão orientam o agente; as configurações de permissão determinam quais ações ele pode executar."#,
    ),
    ("pt", "builtInGroup", r#"Integrado"#),
    ("pt", "customGroup", r#"Personalizado"#),
    (
        "pt",
        "sectionIntro",
        r#"Escolha as ferramentas do agente e como funciona. Use o modo Padrão para tarefas diárias ou o modo Criador para adicionar recursos ao DSH."#,
    ),
    (
        "pt",
        "seatHint",
        r#"Escolha a predefinição de agente para sua nova tarefa"#,
    ),
    (
        "pt",
        "headerHint",
        r#"A predefinição do agente escolhida quando esta tarefa foi iniciada"#,
    ),
    ("pt", "nav", r#"Predefinições de agente"#),
    ("pt", "setDefault", r#"Definir como nova tarefa padrão"#),
    ("pt", "view", r#"Ver configuração"#),
    ("pt", "presetStandardName", r#"Modo padrão"#),
    (
        "pt",
        "presetStandardDescription",
        r#"Trabalhe com código, arquivos e informações. Adequado para a maioria das tarefas, com pesquisa, edição, comandos de terminal e outras ferramentas disponíveis conforme necessário."#,
    ),
    ("pt", "presetPtcName", r#"modo PTC"#),
    (
        "pt",
        "presetPtcDescription",
        r#"Inclui todos os recursos do modo Padrão. Mais adequado para tarefas que chamam ferramentas em lotes e depois filtram, organizam, desduplicam, contam ou resumem os resultados."#,
    ),
    ("pt", "presetMinimalName", r#"Modo mínimo"#),
    (
        "pt",
        "presetMinimalDescription",
        r#"O agente utiliza terminal e leitura de imagens, com compactação de contexto. Útil para testar e comparar seu desempenho básico."#,
    ),
    ("pt", "presetCordisName", r#"Modo criador"#),
    (
        "pt",
        "presetCordisDescription",
        r#"Personalize DSH por meio de conversa. Deixe o agente escrever plug-ins que adicionem recursos ou UI, ou combine ferramentas e prompts para criar seu próprio modo."#,
    ),
    ("pt", "inUse", r#"Novo padrão de tarefa"#),
    ("pt", "noDescription", r#"Nenhuma descrição."#),
    ("pt", "brokenBadge", r#"Falha ao carregar"#),
    (
        "pt",
        "switchRefused",
        r#"Não foi possível mudar para {name}: {reason}"#,
    ),
    (
        "pt",
        "standardUnavailable",
        r#"O modo padrão não está disponível. Restaure-o ou escolha outro modo disponível."#,
    ),
    ("pt", "close", r#"Fechar"#),
    (
        "pt",
        "creatorDraft",
        r#"Deixe o agente me ajudar a criar uma predefinição"#,
    ),
    ("pt", "createPlugin", r#"Deixe o agente criar um plugin"#),
    (
        "pt",
        "createPluginDescription",
        r#"Entre no modo Criador e crie seu próprio plug-in DSH"#,
    ),
    (
        "pt",
        "createPluginChecking",
        r#"Verificando se o modo Criador está disponível"#,
    ),
    (
        "pt",
        "createPluginUnavailable",
        r#"Temporariamente indisponível. Reabra este menu para tentar novamente"#,
    ),
    (
        "pt",
        "createPluginMissing",
        r#"O modo criador não está incluído nesta configuração"#,
    ),
];
