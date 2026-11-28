# Appendix C — English and Simplified Chinese UI copy (generated from client locale dictionaries)

Every product string is locale-owned; GPUI must ship the same keys and the same eight locales (en, zh, ja, es, fr, de, ru, pt). This appendix lists `en` and `zh` verbatim; the other locales live beside them in the same source files. `{name}` placeholders and ICU plurals must be preserved.


## remote-connection (`packages/client/remote-connection/src/client/locales.ts`, 45 keys)

| Key | en | zh |
|---|---|---|
| `pairing.title` | Pairing requests | 配对申请 |
| `pairing.description` | Open this app on the other device and request pairing. Compare the codes before approving. | 在另一台设备上打开此应用并申请配对，核对两端配对码后再批准 |
| `pairing.permission` | Approval gives that browser full access to this app, including approving other devices. | 批准后，该浏览器将获得此应用的完整访问权限，也可以批准其他设备 |
| `pairing.code` | Pairing code | 配对码 |
| `pairing.sourceIp` | Source IP | 来源 IP |
| `pairing.sourceIpUnknown` | Unknown | 未知 |
| `pairing.approve` | Approve | 批准 |
| `pairing.deny` | Deny | 拒绝 |
| `pairing.retry` | Retry | 重试 |
| `pairing.loading` | Loading pairing requests | 正在加载配对申请 |
| `pairing.readFailed` | Could not load requests. Retry to refresh the list. | 无法加载申请，请重试以刷新列表 |
| `pairing.approved` | Request approved | 已批准申请 |
| `pairing.denied` | Request denied | 已拒绝申请 |
| `pairing.unavailable` | This request is no longer awaiting approval | 此申请已不在待审批状态 |
| `pairing.failed` | Could not confirm your decision. Refresh the list before trying again. | 无法确认审批结果，请刷新列表后再试 |
| `title` | Remote connection | 远程连接 |
| `qrTitle` | QR code login | 二维码登录 |
| `addressTitle` | Access address | 访问地址 |
| `addressDescription` | Use the methods below to sign in to DeepSeek Harness on another device. | 通过以下方式，在其他设备上登录并使用 DeepSeek Harness。 |
| `copyLink` | Copy link | 复制链接 |
| `linkWarningTitle` | Keep this login link private | 请勿公开分享登录链接 |
| `linkWarning` | This link contains sign-in credentials; anyone who can reach this address can use it to sign in. Send it only to your own devices; do not share it publicly. Restarting the server invalidates the link. | 此链接包含登录凭据，能访问此地址的人可凭链接登录，请仅发送给自己的设备，勿公开分享；重启服务后链接失效 |
| `linkCopied` | Link copied | 链接已复制 |
| `copyFailed` | Could not copy the login link. Check clipboard permissions and try again. | 无法复制登录链接，请检查剪贴板权限后重试 |
| `generate` | Create QR code | 生成二维码 |
| `regenerate` | Regenerate | 重新生成 |
| `cancel` | Cancel | 取消 |
| `retry` | Try again | 重试 |
| `qr` | One-time login QR code | 一次性登录二维码 |
| `warningTitle` | Keep this code private | 请勿分享登录二维码 |
| `warning` | Anyone with this code can sign in until it is used or expires. Keep it private. | 二维码使用或过期前，持有它的人都可以登录，请勿传播 |
| `httpWarning` | HTTP sends login credentials without encryption. Use only on a trusted network. | HTTP 会明文传输登录凭据，请仅在可信网络中使用 |
| `expires` | Expires in {seconds}s | {seconds} 秒后过期 |
| `used` | Code used. Check your phone to confirm sign-in. | 二维码已使用，请在手机上确认是否已登录 |
| `expired` | This code has expired. Create a new one to sign in. | 二维码已过期，请生成新二维码登录 |
| `replaced` | Another code replaced this one. Create a new code to continue. | 此二维码已被替换，请生成新二维码继续 |
| `loading` | Loading remote connection | 正在加载远程连接 |
| `creating` | Creating login code | 正在生成登录二维码 |
| `cancelling` | Cancelling login code | 正在取消登录二维码 |
| `unreachable-host` | This address cannot be used to sign in from another device; configure a reachable address, such as a LAN address or an already configured public or VPN address. | 当前地址无法用于跨设备登录。请用另一台设备能访问的地址重新启动服务。⏎两台设备在同一局域网时，可用局域网 IP。⏎通过 VPN 或公网访问时，可用已开通访问的 VPN 地址或公网 IP。 |
| `untrusted-host` | Allow this address in the Host’s trusted hosts before using either login method. | 请先将此访问地址加入 Host 的可信主机配置，才能使用下方的登录方式 |
| `loadFailed` | Could not load remote connection settings. Try again. | 无法加载远程连接设置，请重试 |
| `createFailed` | Could not confirm code creation. A code may still be valid; creating a new one replaces it. | 无法确认二维码是否生成，可能仍有有效二维码；生成新二维码会将其替换 |
| `cancelFailed` | Could not confirm cancellation. This code may still work; try cancelling again. | 无法确认是否已取消，此二维码可能仍然有效，请重试取消 |
| `statusFailed` | Could not confirm this code’s status. It may still work; retry or cancel it. | 无法确认二维码状态，它可能仍然有效，请重试或取消 |

## ui-account-notifications (`packages/client/ui-account-notifications/src/client/locales.ts`, 1 keys)

| Key | en | zh |
|---|---|---|
| `close` | Close | 关闭 |

## ui-action-cards (`packages/client/ui-action-cards/src/client/locales.ts`, 11 keys)

| Key | en | zh |
|---|---|---|
| `expandBrief` | Show more | 展开 |
| `collapseBrief` | Show less | 收起 |
| `dismiss` | Not now | 暂不需要 |
| `dismissed` | Dismissed | 已忽略 |
| `unavailable` | This action is unavailable. Check the plugin in Plugins. | 暂时无法执行，请到插件页面查看 |
| `transport` | Could not confirm the result. Reconnect and check the card before retrying. | 暂时无法确认结果，请重新连接并查看卡片状态后再重试 |
| `settings.title` | Personalized recommendations | 个性化推荐 |
| `settings.description` | Shows recommendation cards below the answer for what you want from DSH | 针对你对 DSH 的个性化需求，在回答下方展示推荐卡片 |
| `settings.details` | When you want a page or small tool you can keep, it proposes a new personalized page, built in the background after you click Create; when you ask how to do something in this app or say a capability is missing, it recommends the built-in plugin that provides it, turned on when you click Enable. | 想要能长期使用的页面或小工具时，提议新增个性化页面，点击创建后在后台生成；问到本应用怎么做某件事或缺少某项能力时，推荐对应的内置插件，点击启用后开启。 |
| `settings.detailsLabel` | About personalized recommendations | 个性化推荐说明 |
| `settings.error` | Could not save. Please try again. | 保存失败，请重试 |

## ui-agent-preset (`packages/client/ui-agent-preset/src/client/locales.ts`, 47 keys)

| Key | en | zh |
|---|---|---|
| `modeExplanation` | Mode details | 模式说明 |
| `howToUse` | How to use | 如何使用 |
| `guideSections` | Guide sections | 帮助内容 |
| `guideExampleTask` | Example task | 示例任务 |
| `guideCopy` | Copy | 复制 |
| `guideCopied` | Copied | 已复制 |
| `guideFootnotes` | Footnotes | 脚注 |
| `guideStandardIntro` | Choose Standard mode when starting a new task. Describe what you want to accomplish, point to the relevant files, and explain how to check the result. | 新建任务时选择「标准模式」，说明要完成什么、相关文件在哪里，以及怎样判断任务完成。 |
| `guideStandardExplanation` | ### How it works⏎⏎The agent calls tools directly to read and edit files, search, and run terminal commands. It includes Skills, planning, goals, subagents, workflows, plugin management, read-only runtime inspection, and context compaction.⏎⏎For questions about DSH and plugin or preset work you request, the dsh-doc skill guides the agent to the installed documentation and source. Its instructions load only when requested or relevant; loading it does not change files, tools, or the profile.⏎⏎### When to choose it⏎⏎Start here for everyday coding, file work, and research. Standard mode can also write scripts and process files in batches. PTC changes how tool calls are organized; it is not required for batch tasks. | ### 工作方式⏎⏎Agent 直接调用工具来读写文件、检索资料和执行终端命令。包含 Skills、计划、目标、子 Agent、工作流、插件管理、只读运行时检查和上下文压缩等能力。⏎⏎对于 DSH 相关问题以及你要求的插件或预设工作，dsh-doc skill 引导 Agent 查阅已安装的文档和源码。其指令仅在被要求加载或与当前任务相关时加载；加载该 skill 不会改变文件、工具或 profile。⏎⏎### 什么时候选⏎⏎日常编程、文件处理和资料整理可以从这里开始。标准模式也能编写脚本、批量处理文件；PTC 改变的是工具调用方式，批量任务并不必须使用 PTC。 |
| `guideStandardUsage` | ### Fix a bug⏎⏎> Find out why submitting the search form twice makes the results disappear. Fix it and run the relevant tests. Explain the cause and what changed.⏎⏎Expected output: a code change, the relevant test results, and an explanation of the cause.⏎⏎### Organize project notes⏎⏎> Read the Markdown notes in this project. Summarize the agreed decisions and open questions, with links to the source files.⏎⏎Expected output: a summary with references that you can check against the original notes. | ### 修复一个问题⏎⏎> 搜索表单连续提交两次后，结果会消失。请定位原因、修复问题并运行相关测试，最后说明原因和修改内容。⏎⏎预期产出：代码修改、相关测试结果，以及问题原因说明。⏎⏎### 整理项目资料⏎⏎> 阅读项目中的 Markdown 记录，整理已经达成的结论和仍待确认的问题，并附上对应文件链接。⏎⏎预期产出：一份带来源引用的总结，方便回到原文核对。 |
| `guidePtcIntro` | Choose PTC mode when starting a new task. Specify the input files, processing rules, and output format. The agent writes the code. | 新建任务时选择「PTC 模式」，说明输入文件、处理规则和输出格式。代码由 Agent 编写。 |
| `guidePtcExplanation` | ### How tools are called⏎⏎PTC means Programmatic Tool Calling. In this built-in preset, the agent uses run_code to write a TypeScript program that calls tools through a generated SDK. The program can use loops, conditions, error handling, and concurrent calls where appropriate.⏎⏎### What reaches the model⏎⏎Tool results first reach the program, which can filter and combine them. The model receives what the program prints or returns; image results are attached separately. Nested tool calls are still recorded and remain subject to tool permissions.⏎⏎### Compared with Standard mode⏎⏎Both modes can handle coding and batch tasks. Standard mode exposes individual tools directly; PTC organizes tool calls in code. The current PTC preset leaves the workflow tool disabled. Speed and token use depend on the task and how the program handles its results. | ### 怎样调用工具⏎⏎PTC 是 Programmatic Tool Calling，即通过程序调用工具。当前内置预设让 Agent 通过 run_code 编写 TypeScript 程序，使用生成的工具 SDK 发起调用。程序可以组织循环、条件判断、错误处理，以及适合并发执行的调用。⏎⏎### 哪些结果交给模型⏎⏎工具返回的数据先交给程序，经过筛选、计算或合并，再通过输出或返回值交给模型；图片结果会另行附加。程序中的工具调用仍会被记录，也仍受工具权限约束。⏎⏎### 与标准模式的区别⏎⏎两种模式都能编程、批量处理文件。标准模式直接向模型提供各个工具；PTC 让模型用代码组织工具调用。当前 PTC 预设未启用 workflow 工具。速度和 token 用量取决于具体任务与结果处理方式。 |
| `guidePtcUsage` | ### Check a set of configuration files⏎⏎> Check all JSON files in configs/. List missing required fields and invalid values against schema.json. Save a CSV with one row per issue. Include unreadable files in the report and keep checking the rest. Leave the original files unchanged.⏎⏎Expected output: an issue summary and a CSV report. The program can repeat the same checks, handle individual failures, and collect the results.⏎⏎### Summarize error logs⏎⏎> Analyze the log files in logs/. Group errors by service and error type. Show the ten most frequent groups and one example from each. Save the full counts to a CSV.⏎⏎Expected output: the top error groups and a complete count table. Intermediate data can be aggregated in the program before the summary reaches the model. | ### 批量检查配置文件⏎⏎> 检查 configs/ 下所有 JSON 文件，按照 schema.json 找出缺失字段和不合法的值。每个问题写成 CSV 中的一行；读取失败的文件也记入报告，继续检查其余文件。保留原文件。⏎⏎预期产出：问题汇总和一份 CSV 报告。程序可以对多份文件执行相同检查，处理单个文件的失败，再汇总结果。⏎⏎### 汇总错误日志⏎⏎> 分析 logs/ 下的日志，按服务和错误类型统计次数，列出出现最多的十类错误，每类保留一条示例。完整统计另存为 CSV。⏎⏎预期产出：高频错误摘要和完整统计表。中间数据可以先在程序中聚合，再把汇总交给模型。 |
| `guideMinimalIntro` | Choose Minimal mode for a new task. For a comparison, hold the model, permissions, input, and starting workspace state constant across runs. | 新建任务时选择「极简模式」。做对照测试时，保持模型、权限、任务输入和工作区起始状态一致。 |
| `guideMinimalExplanation` | ### What is included⏎⏎One persistent shell tool, read_image, and a fixed system prompt. Image reading requires an image-capable model. Older history is compacted automatically under context pressure; use /compact while the agent is idle to compact it manually. The built-in preset does not load Skills, planning, or the standard runtime context.⏎⏎### When to choose it⏎⏎Use it as a baseline for experiments and comparisons. It can still read files and execute scripts through shell commands, but offers fewer built-in ways to manage a long task. Fewer tools does not necessarily make it easier for a beginner. | ### 保留哪些能力⏎⏎提供持久 Shell 和 read_image 工具，并使用固定系统提示词。读取图片需要支持图片输入的模型。上下文压力达到阈值时自动压缩较早历史；Agent 空闲时可输入 /compact 手动压缩。内置预设不加载 Skills、计划，也不注入标准运行时上下文。⏎⏎### 什么时候选⏎⏎适合作为实验和对照测试的基线。Agent 仍能通过终端命令读写文件、运行脚本，但缺少管理长任务的内置辅助能力。工具少，不代表对新手更容易。 |
| `guideMinimalUsage` | ### Compare performance on a small bug fix⏎⏎> Run the tests for this project, find the cause of the failure, and make the smallest fix. Run the relevant tests again and report the result.⏎⏎Run the same task separately in Standard and Minimal modes from the same starting state. Compare task completion, tool calls, and the resulting changes. Minimal mode performs the work through terminal commands. | ### 对比基础修复表现⏎⏎> 运行这个项目的测试，找出失败原因，做最小修复，再运行相关测试并报告结果。⏎⏎分别用标准模式和极简模式，从相同的工作区状态执行这条任务，对比完成情况、工具调用和最终修改。极简模式会通过终端命令完成这些操作。 |
| `guideCordisIntro` | Choose Creator mode for a new task. Describe the capability you want, where it should appear, and how you will verify it. | 新建任务时选择「创造模式」，说明希望增加什么能力、从哪里使用，以及怎样验证效果。 |
| `guideCordisExplanation` | ### What you can create⏎⏎Creator mode focuses on customizing DSH. It shares read-only runtime inspection and dsh-doc guidance with Standard mode. The agent can create a plugin that adds a capability or UI, or a preset that combines tools and prompts for a particular job.⏎⏎### Plugins and modes⏎⏎A plugin adds capabilities to DSH, such as a tool, a service connection, or a UI entry. A mode is an agent preset that selects tools and defines how the agent works in a task. A plugin can be included in a custom preset.⏎⏎### How the result takes effect⏎⏎Ask the agent to install and verify the result, not just generate source code. A plugin may load immediately or require a restart, depending on what it changes. A newly created preset is selected when starting a new task. | ### 可以创造什么⏎⏎创造模式专注于定制 DSH。它与标准模式共用只读运行时检查和 dsh-doc 指引。Agent 可以创建插件来添加能力或界面，也可以创建预设，为特定工作组合工具和提示词。⏎⏎### 插件与模式的关系⏎⏎插件为 DSH 增加能力，例如工具、服务连接或界面入口。模式是一份 Agent 预设，用来选择任务可用的工具，并约定 Agent 的工作方式。自定义模式中也可以使用自己开发的插件。⏎⏎### 怎样让成果生效⏎⏎可以要求 Agent 完成安装并验证实际效果。插件可能即时加载，也可能需要重启，取决于修改内容；新建的模式在创建新任务时选择。 |
| `guideCordisUsage` | ### Add a UI⏎⏎> Create a DSH plugin that adds a project notes entry to the sidebar. Let me browse the Markdown files in this workspace and preview a selected note. Install it and verify that the page opens.⏎⏎Expected output: an installed plugin with a working entry and preview page, plus any remaining activation steps.⏎⏎### Add a tool⏎⏎> Create a plugin with a tool that reads this project’s test report and summarizes the failed tests. Register it and verify it with a sample report.⏎⏎Expected output: a plugin with a callable tool and a verified sample call.⏎⏎### Create my own mode⏎⏎> Create a “Code review” mode based on Standard mode. Have it prioritize potential bugs and test gaps, cite file paths and lines, and ask before modifying files. Save it as a selectable preset.⏎⏎Expected output: a custom preset for new tasks. These review instructions guide the agent; permission settings determine which actions it can execute. | ### 添加一个界面⏎⏎> 帮我写一个 DSH 插件，在侧栏增加「项目笔记」入口，列出当前工作区的 Markdown 文件，点击后能预览内容。完成安装并验证页面能打开。⏎⏎预期产出：带侧栏入口和预览页的插件，以及仍需完成的生效步骤。⏎⏎### 添加一个工具⏎⏎> 写一个插件，提供读取项目测试报告、汇总失败用例的工具。注册工具，并用一份示例报告验证调用结果。⏎⏎预期产出：可调用的新工具，以及一次示例调用的验证结果。⏎⏎### 创建自己的模式⏎⏎> 基于标准模式创建「代码审查」模式，优先检查潜在错误和测试缺口，指出文件与行号，修改文件前先询问我。保存成可选择的预设。⏎⏎预期产出：可在新任务中选择的自定义模式。审查要求用于指导 Agent，实际可执行的操作仍由权限设置决定。 |
| `builtInGroup` | Built-in | 内置 |
| `customGroup` | Custom | 自定义 |
| `sectionIntro` | Choose the agent’s tools and how it works. Use Standard mode for everyday tasks, or Creator mode to add capabilities to DSH. | 选择 Agent 的工具和工作方式。日常任务用「标准模式」，扩展 DSH 的能力用「创造模式」。 |
| `seatHint` | Choose the agent preset for your new task | 选择新任务使用的 Agent 预设 |
| `headerHint` | The agent preset chosen when this task started | 本任务的 Agent 预设，在任务开始时确定 |
| `nav` | Agent presets | Agent 预设 |
| `setDefault` | Set as new task default | 设为新任务默认 |
| `view` | View configuration | 查看配置 |
| `presetStandardName` | Standard mode | 标准模式 |
| `presetStandardDescription` | Work with code, files, and information. Suitable for most tasks, with search, editing, terminal commands, and other tools available as needed. | 处理代码、文件和资料，适合大多数任务。Agent 会按需使用检索、编辑和终端等工具。 |
| `presetPtcName` | PTC mode | PTC 模式 |
| `presetPtcDescription` | Includes all Standard mode capabilities. Better suited to tasks that call tools in batches and then filter, organize, deduplicate, count, or summarize the results. | 包含标准模式的所有能力，更适合批量调用工具，并对结果进行筛选、整理、去重、统计或汇总的任务。 |
| `presetMinimalName` | Minimal mode | 极简模式 |
| `presetMinimalDescription` | The agent uses a terminal and image reading, with context compaction. Useful for testing and comparing its basic performance. | Agent 使用终端和图片读取工具，并支持上下文压缩，适合测试和对比其基础表现。 |
| `presetCordisName` | Creator mode | 创造模式 |
| `presetCordisDescription` | Customize DSH through conversation. Let the agent write plugins that add features or UI, or combine tools and prompts to create your own mode. | 用对话定制 DSH：让 Agent 编写插件，添加新功能或界面；也能组合工具和提示词，创建自己的模式。 |
| `inUse` | New task default | 新任务默认 |
| `noDescription` | No description. | 暂无描述。 |
| `brokenBadge` | Failed to load | 加载失败 |
| `switchRefused` | Could not switch to {name}: {reason} | 无法切换到「{name}」：{reason} |
| `standardUnavailable` | Standard mode is unavailable. Restore it or choose another available mode. | 标准模式不可用，请恢复该模式或选择其他可用模式。 |
| `close` | Close | 关闭 |
| `creatorDraft` | Let the agent help me create a preset | 让 Agent 帮我创建预设模式 |
| `createPlugin` | Let the agent create a plugin | 让 Agent 创建插件 |
| `createPluginDescription` | Enter Creator mode and make your own DSH plugin | 进入创造模式，制作属于你的 DSH 插件 |
| `createPluginChecking` | Checking whether Creator mode is available | 正在确认创造模式是否可用 |
| `createPluginUnavailable` | Temporarily unavailable. Reopen this menu to retry | 暂时不可用，请重新打开菜单重试 |
| `createPluginMissing` | Creator mode is not included in this configuration | 当前配置未提供创造模式 |

## ui-agent-team (`packages/client/ui-agent-team/src/client/locales.ts`, 34 keys)

| Key | en | zh |
|---|---|---|
| `progress.completed` | {count} completed | {count} 已完成 |
| `progress.active` | {count} in progress | {count} 进行中 |
| `progress.pending` | {count} pending | {count} 待处理 |
| `list.more` | Show {count} more | 显示其余 {count} 个 |
| `list.less` | Show less | 收起 |
| `list.foldName` | {label} (shared tasks) | {label}（共享任务） |
| `command.title` | Agent teamwork | 智能体团队协作 |
| `command.running` | Running | 执行中 |
| `command.done` | Completed | 已完成 |
| `command.failed` | Failed | 执行失败 |
| `command.failedReason` | Failed: {reason} | 执行失败：{reason} |
| `mode.label` | Enable agent teamwork | 开启智能体团队协作 |
| `mode.on` | On | 开启 |
| `mode.off` | Off | 关闭 |
| `mode.description` | Coordinate work and progress across agents with a shared task board for better results on complex tasks, with correspondingly higher token costs. | 通过共享任务板协调多个智能体的分工与进度，复杂任务表现更佳，token 开销也相应更高。 |
| `mode.failed` | Could not confirm the agent teamwork setting was saved. Try again: {message} | 无法确认智能体团队协作设置已保存，请重试：{message} |
| `disable.title` | Disable agent teamwork? | 确认关闭智能体团队协作？ |
| `disable.description` | Disabling agent teamwork during a conversation stops the use of shared task tools and team coordination instructions. | 对话过程中关闭智能体团队协作，将停止共享任务工具和团队协调指令。 |
| `disable.warning` | Disabling it may affect cache reuse, increase subsequent token usage and costs, and affect collaboration on the current task. | 关闭后可能影响缓存复用、增加后续 token 用量与开销，并影响当前任务的协作效果。 |
| `disable.cancel` | Cancel | 取消 |
| `disable.confirm` | Disable | 确认关闭 |
| `disable.close` | Close | 关闭 |
| `loading` | Loading task board… | 正在加载任务板… |
| `unavailable` | Task board is unavailable | 任务板暂不可用 |
| `failure` | Invalid persisted task record: {message} | 任务记录无效：{message} |
| `empty` | No shared tasks yet. Create them through the conversation. | 暂无共享任务，可以通过对话创建 |
| `tasks` | Shared tasks | 共享任务 |
| `owner` | Owner | 负责人 |
| `unowned` | Unowned | 未分配 |
| `hover.owner` | Owner: {name} | 负责人：{name} |
| `blocked` | Blocked by dependencies | 被依赖阻塞 |
| `status.pending` | Pending | 待处理 |
| `status.in_progress` | In progress | 进行中 |
| `status.completed` | Completed | 已完成 |

## ui-approval (`packages/client/ui-approval/src/client/locales.ts`, 7 keys)

| Key | en | zh |
|---|---|---|
| `waiting` | Waiting for approval | 等待审批 |
| `detail.aria` | Approval details | 审批详情 |
| `escalation` | Tool {toolName} requests privileged execution | 工具 {toolName} 请求越权执行 |
| `reject` | Reject | 拒绝 |
| `allow` | Allow | 允许 |
| `allowOnce` | Allow once | 允许一次 |
| `allowAlways` | Always allow | 始终允许 |

## ui-commands (`packages/client/ui-commands/src/client/locales.ts`, 28 keys)

| Key | en | zh |
|---|---|---|
| `section.add` | Add | 添加 |
| `section.commands` | Commands | 指令 |
| `label.goal` | Goal | 目标 |
| `label.plan` | Plan | 计划 |
| `label.feedback` | Feedback | 反馈 |
| `label.compact` | Compact | 压缩 |
| `label.permission` | Permission | 权限 |
| `label.export` | Export | 下载日志 |
| `description.goal` | Set or view the goal for a long-running task | 设置或查看长期任务目标 |
| `description.plan` | Enter or leave plan mode | 进入或退出计划模式 |
| `description.feedback` | Record feedback about this session | 发送关于当前会话的反馈 |
| `description.compact` | Compact older conversation history | 压缩以上对话内容 |
| `description.permission` | Switch the permission preset (sandbox mode + approval policy) | 切换权限预设（沙箱模式与审批策略） |
| `description.export` | Download this Session log as a ZIP archive | 将当前会话内容导出为 ZIP |
| `token.goal` | goal | 目标 |
| `token.plan` | plan | 计划 |
| `token.feedback` | feedback | 反馈 |
| `token.compact` | compact | 压缩 |
| `token.permission` | permission | 权限 |
| `token.export` | export | 导出 |
| `search.placeholder` | Search… | 搜索… |
| `search.aria` | Filter options | 筛选选项 |
| `status.loading` | Loading options… | 正在加载选项… |
| `status.applying` | Applying… | 正在应用… |
| `status.empty` | No options | 无选项 |
| `overlay.aria` | /{command} options | /{command} 选项 |
| `listbox.aria` | /{command} matches | /{command} 匹配项 |
| `notice.attachmentsUnsupported` | /{command} does not accept attachments; remove them first | /{command} 不接受附件，请先移除附件 |

## ui-connector-account (`packages/client/ui-connector-account/src/client/locales.ts`, 5 keys)

| Key | en | zh |
|---|---|---|
| `close` | Close | 关闭 |
| `action.cancel` | Cancel | 取消 |
| `activation.later` | Later | 稍后 |
| `failure.details` | Diagnostic: {details} | 排障信息：{details} |
| `notice.action-failed` | The action did not finish. Try again. | 操作未完成，请重试 |

## packages/client/ui-context-menu/src/client/locales.ts

(no flat `en` export; exports: dictionaries)

## ui-conversation (`packages/client/ui-conversation/src/client/locales.ts`, 400 keys)

| Key | en | zh |
|---|---|---|
| `quote.remove` | Remove quote | 移除引用 |
| `shortcut.newline` | New line | 换行 |
| `shortcut.complementary` | Use the complementary Queue / Steer action | 使用互补的 Queue／Steer 方式 |
| `shortcut.slash` | Open command menu | 打开命令菜单 |
| `shortcut.mention` | Open reference menu | 打开引用菜单 |
| `hint.plan` | describe your task to generate plan | 描述你的任务以生成计划 |
| `hint.goal` | describe the objective for a long-running task | 输入目标，智能体将持续执行 |
| `hint.goal.active` | goal active — edit / pause / resume / clear | 当前目标进行中。可输入 edit 修改 / pause 暂停 / resume 继续 / clear 清除 |
| `placeholder.plan` | describe your task to generate plan | 描述你的任务以生成计划 |
| `placeholder.default` | Message or run a task, / commands, @ files or sessions | 发消息或创建任务, / 调用指令, @ 文件或对话 |
| `placeholder.unavailable` | Session unavailable | 会话不可用 |
| `placeholder.hero` | Describe what you want to build, / commands, @ files or sessions | 描述你想要构建的内容, / 调用指令, @ 文件或对话 |
| `placeholder.workspace` | Choose a workspace to start | 选择一个工作区开始 |
| `placeholder.steerQueue` | Cmd/Ctrl+Enter steers all queued messages | Cmd/Ctrl+Enter 插话发送全部排队消息 |
| `input.commands` | Add files or run commands | 添加文件或调用指令 |
| `input.file` | File | 文件 |
| `input.stop` | Stop generating | 停止生成 |
| `input.send` | Send message | 发送消息 |
| `input.continue` | Continue generating | 继续生成 |
| `input.sending` | Sending message | 正在发送消息 |
| `input.send.queue` | Queue message | 排队发送 |
| `input.send.steer` | Steer message | 插话发送 |
| `attachment.pending` | Pending attachments | 待发送附件 |
| `attachment.scrollLeft` | Scroll attachments left | 向左滚动附件 |
| `attachment.scrollRight` | Scroll attachments right | 向右滚动附件 |
| `attachment.dropTitle` | Drag files or images here to add them | 文件或图片拖动到此处即可添加 |
| `attachment.dropDesc` | Image limit: up to {count} images, {size} each | 图片限制：最多 {count} 张，每张 {size} |
| `attachment.dropBlocked` | Files and images cannot be added right now | 当前无法添加文件或图片 |
| `attachment.directoryDesktopOnly` | Folders can only be added in the desktop app; add individual files in the browser | 只有桌面端支持添加文件夹，浏览器里请添加单个文件 |
| `attachment.pathUnavailable` | Could not obtain the folder path; drag it in again | 无法获取文件夹路径，请重新拖入 |
| `attachment.pathUnsupported` | The path contains characters a reference cannot carry; rename it and try again | 路径含有无法引用的字符，请改名后再试 |
| `image.pending` | Pending images | 待发送图片 |
| `attachments.unavailable` | Some draft attachments are no longer available; add them again | 部分草稿附件已失效，请重新添加 |
| `image.openOriginal` | View original | 查看原图 |
| `image.openOriginalLabel` | {label}, click to view original | {label}，点击查看原图 |
| `image.remove` | Remove image {name} | 移除图片 {name} |
| `image.original` | Original image | 原图 |
| `image.label` | Image | 图片 |
| `image.loadFailed` | Image failed to load; click to retry | 图片加载失败，点击重试 |
| `image.loading` | Loading image… | 图片加载中… |
| `image.preview` | Original image preview | 原图预览 |
| `image.closePreview` | Close original image preview | 关闭原图预览 |
| `image.unsupportedType` | Only PNG, JPG, WebP, and GIF images are supported | 仅支持 PNG、JPG、WebP、GIF 格式的图片 |
| `image.tooMany` | A message can include up to {count} images | 一条消息最多添加 {count} 张图片 |
| `image.fileTooLarge` | Each image must be smaller than {size} | 单张图片不能超过 {size} |
| `image.totalTooLarge` | Images exceed {size} in total; remove some and try again | 图片总大小超过 {size}，请移除部分图片 |
| `image.tooManyPixels` | Image resolution is too high; compress it and try again | 图片分辨率过大，请压缩后重试 |
| `image.dimensionTooLarge` | Image sides must be at most {size}px; downscale it and try again | 图片宽高不能超过 {size}px，请缩小后重试 |
| `image.modelUnsupported` | The current model does not support images; switch to a model that does | 当前模型不支持图片，请切换支持图片的模型 |
| `image.sendFailed` | Sending images failed ({reason}); re-add them and try again | 图片发送失败（{reason}），请重新添加图片后再试 |
| `file.pending` | Pending files | 待发送文件 |
| `file.remove` | Remove file {name} | 移除文件 {name} |
| `file.uploading` | Uploading… | 上传中… |
| `file.uploadFailed` | Upload failed; click to retry | 上传失败，点击重试 |
| `file.retry` | Retry uploading {name} | 重试上传 {name} |
| `file.stillUploading` | Files are still uploading; send after they finish | 文件还在上传，请等待上传完成后发送 |
| `file.sessionUnavailable` | Session unavailable; files cannot be uploaded | 会话不可用，无法上传文件 |
| `file.notStaged` | The file has not finished uploading; re-add it and try again | 文件尚未上传成功，请重新添加后再试 |
| `file.label` | File | 文件 |
| `context.aria` | {percent} of context used | 上下文已用 {percent} |
| `context.used` | of context used | 上下文已用 |
| `context.system` | System prompt | 系统提示词 |
| `context.tools` | Tool definitions | 工具定义 |
| `context.messages` | Messages | 对话消息 |
| `settings.enter.title` | Send behavior while busy | 繁忙时的发送行为 |
| `settings.enter.description` | What Enter and the Send button do while the agent is running; Cmd/Ctrl+Enter uses the other behavior | 智能体运行时 Enter 键和发送按钮的行为；Cmd/Ctrl+Enter 使用另一行为 |
| `settings.enter.queue` | Queue | 排队发送 |
| `settings.enter.steer` | Steer | 插话发送 |
| `hero.headline` | Into the Unknown | 探索未至之境 |
| `hero.preview` | Preview | 预览版 |
| `hero.chooseWorkspace` | Choose workspace | 选择工作区 |
| `header.more` | More actions | 更多操作 |
| `session.hierarchy` | Session hierarchy | 会话层级 |
| `session.moreViews` | More conversation views | 更多会话视图 |
| `todo.title` | To-dos | 任务 |
| `todo.progress.done` | {done} completed | {done} 已完成 |
| `todo.progress.active` | {active} in progress | {active} 进行中 |
| `todo.progress.pending` | {pending} pending | {pending} 待处理 |
| `todo.status.completed` | Completed | 已完成 |
| `todo.status.inProgress` | In progress | 进行中 |
| `todo.status.pending` | Pending | 待处理 |
| `todo.rowTitle` | Update to-do list | 更新任务清单 |
| `tool.title.createGoal` | Create goal | 创建目标 |
| `tool.title.getGoal` | View goal | 查看目标 |
| `tool.title.updateGoal` | Update goal | 更新目标 |
| `tool.preparing.content` | {kilobytes}KB | {kilobytes}KB |
| `tool.title.createSchedule` | Create automation task | 创建自动化任务 |
| `tool.title.listSchedules` | List automation tasks | 查看自动化任务 |
| `tool.title.viewSchedule` | View automation task | 查看自动化任务详情 |
| `tool.title.editSchedule` | Edit automation task | 编辑自动化任务 |
| `tool.title.deleteSchedule` | Delete automation task | 删除自动化任务 |
| `tool.title.updateSchedule` | Update automation task | 修改自动化任务 |
| `detail.state` | Status | 状态 |
| `detail.todo.completed` | Completed | 已完成 |
| `detail.todo.in_progress` | In progress | 进行中 |
| `detail.todo.pending` | Pending | 待处理 |
| `detail.todo.empty` | The to-do list is empty | 任务清单为空 |
| `todo.diff.initial` | Initial list | 首次记录 |
| `todo.diff.compare` | Changes since the previous list | 与上次清单相比 |
| `todo.diff.unavailable` | Previous list unavailable | 旧清单不可用 |
| `todo.diff.noChanges` | No changes to the list | 清单没有变化 |
| `todo.diff.added` | {count} added | 新增 {count} |
| `todo.diff.updated` | {count} updated | 更新 {count} |
| `todo.diff.removed` | {count} removed | 移除 {count} |
| `todo.diff.unchanged` | {count} unchanged | {count} 项未变化 |
| `todo.diff.addedItem` | Added | 新增 |
| `todo.diff.updatedItem` | Status changed | 状态变化 |
| `todo.diff.movedItem` | Reordered | 顺序调整 |
| `todo.diff.removedItem` | Removed | 移除 |
| `detail.goal.empty` | No goal | 没有目标 |
| `detail.goal.active` | Active | 进行中 |
| `detail.goal.disarmed` | Awaiting continuation | 等待继续 |
| `detail.goal.paused` | Paused | 已暂停 |
| `detail.goal.blocked` | Blocked | 受阻 |
| `detail.goal.complete` | Completed | 已完成 |
| `detail.goal.rounds` | Rounds | 执行轮次 |
| `detail.goal.reason` | Blocker | 受阻原因 |
| `detail.days` | {count} d | {count} 天 |
| `detail.hours` | {count} h | {count} 小时 |
| `detail.minutes` | {count} min | {count} 分钟 |
| `detail.seconds` | {count} s | {count} 秒 |
| `detail.schedule.once` | Once | 单次 |
| `detail.schedule.every` | Every {interval} | 每 {interval} |
| `detail.schedule.when` | Scheduled for | 计划时间 |
| `detail.schedule.frequency` | Repeat | 重复 |
| `detail.schedule.scheduled` | Scheduled | 等待触发 |
| `detail.schedule.overdue` | Overdue, awaiting session resume | 已到期，等待会话恢复 |
| `detail.schedule.active` | Enabled | 已开启 |
| `detail.schedule.paused` | Paused | 已暂停 |
| `detail.schedule.ended` | Ended | 已结束 |
| `detail.schedule.empty` | No automation tasks | 没有自动化任务 |
| `detail.schedule.deleted` | Deleted | 已删除 |
| `detail.schedule.count` | {count} automation tasks | {count} 个自动化任务 |
| `detail.schedule.daily` | Every day at {time} ({zone}) | 每天 {time}（{zone}） |
| `detail.schedule.weekly` | Weekly on {days} at {time} ({zone}) | 每周 {days} {time}（{zone}） |
| `detail.schedule.cron` | Cron {expression} ({zone}) | Cron {expression}（{zone}） |
| `detail.schedule.custom` | Custom | 自定义 |
| `detail.weekday.1` | Mon | 周一 |
| `detail.weekday.2` | Tue | 周二 |
| `detail.weekday.3` | Wed | 周三 |
| `detail.weekday.4` | Thu | 周四 |
| `detail.weekday.5` | Fri | 周五 |
| `detail.weekday.6` | Sat | 周六 |
| `detail.weekday.7` | Sun | 周日 |
| `detail.weekday.join` | ,  | 、 |
| `tool.title.inspectProviders` | Inspect providers | 检查提供方 |
| `tool.title.queryRuntime` | Query runtime | 查询运行时 |
| `tool.title.inspectPlugins` | Inspect plugins | 检查动态插件 |
| `tool.title.workflow` | Run workflow | 运行工作流 |
| `tool.title.ralph` | Run ralph loop | 运行循环工作流 |
| `tool.title.readEvent` | Read event | 读取事件 |
| `tool.title.searchEvents` | Search events | 搜索事件 |
| `tool.title.traceEvent` | Trace event | 追踪事件 |
| `tool.title.searchSessions` | Search sessions | 搜索会话 |
| `tool.title.traceSession` | Trace session | 追踪会话 |
| `tool.title.listModels` | List models | 查看可用模型 |
| `tool.title.subagent` | Create subagent | 创建子智能体 |
| `tool.title.subagentFork` | Fork subagent | 派生子智能体 |
| `tool.title.listAgents` | List subagents | 查看子智能体 |
| `tool.title.sendMessage` | Send message | 发送消息 |
| `tool.title.interruptAgent` | Interrupt agent | 中断智能体 |
| `tool.title.listJobs` | List background jobs | 查看后台任务 |
| `tool.title.readJob` | Read job output | 读取任务输出 |
| `tool.title.killJob` | Cancel background job | 取消后台任务 |
| `tool.title.openTerminal` | Open terminal | 创建终端 |
| `tool.title.readTerminal` | Read terminal | 读取终端 |
| `tool.title.listTerminals` | List terminals | 查看终端 |
| `tool.title.signalTerminal` | Signal terminal | 发送终端信号 |
| `tool.title.closeTerminal` | Close terminal | 关闭终端 |
| `tool.title.lsp` | Query code symbols | 查询代码符号 |
| `tool.title.findDefinition` | Find definition | 查找定义 |
| `tool.title.findReferences` | Find references | 查找引用 |
| `tool.title.findImplementation` | Find implementation | 查找实现 |
| `tool.title.hoverSymbol` | Inspect symbol | 查看符号信息 |
| `tool.title.spawnTeammate` | Create teammate | 创建队友 |
| `tool.title.createTeamTask` | Create team task | 创建团队任务 |
| `tool.title.getTeamTask` | Read team task | 读取团队任务 |
| `tool.title.updateTeamTask` | Update team task | 更新团队任务 |
| `tool.title.listTeamTasks` | List team tasks | 查看团队任务 |
| `tool.title.waitAgent` | Waiting for messages… | 等待消息… |
| `detail.recordedResult` | Recorded result | 调用结果 |
| `detail.empty` | No results | 暂无结果 |
| `detail.none` | None | 无 |
| `detail.yes` | Yes | 是 |
| `detail.no` | No | 否 |
| `detail.moreInInspect` | {count} more items available in Inspect | 另有 {count} 项，可在「查看」中读取 |
| `detail.status.running` | Running | 运行中 |
| `detail.status.idle` | Idle | 空闲 |
| `detail.status.ready` | Ready | 就绪 |
| `detail.status.inactive` | Inactive | 未运行 |
| `detail.status.provisioning` | Provisioning | 准备中 |
| `detail.status.failed` | Failed | 失败 |
| `detail.status.corrupt` | Corrupt | 已损坏 |
| `detail.status.unsupported` | Unsupported | 不支持 |
| `detail.status.unavailable` | Unavailable | 不可用 |
| `detail.status.completed` | Completed | 已完成 |
| `detail.status.deleted` | Deleted | 已删除 |
| `detail.status.killed` | Cancelled | 已取消 |
| `detail.status.accepted` | Accepted | 已接收 |
| `detail.status.queued` | Queued | 已入队 |
| `detail.status.exited` | Exited | 已退出 |
| `detail.field.id` | ID | ID |
| `detail.field.revision` | Revision | 版本 |
| `detail.field.platform` | Platform | 平台 |
| `detail.field.provider` | Provider | 提供方 |
| `detail.field.model` | Model | 模型 |
| `detail.field.role` | Role | 角色 |
| `detail.field.context` | Context | 上下文 |
| `detail.field.owner` | Owner | 负责人 |
| `detail.field.ready` | Ready | 可开始 |
| `detail.field.dependencies` | Dependencies | 前置任务 |
| `detail.field.writeScopes` | Write scopes | 文件范围 |
| `detail.field.warnings` | Warnings | 提示 |
| `detail.field.diagnostics` | Diagnostics | 诊断 |
| `detail.field.methods` | Methods | 方法 |
| `detail.field.inputSchema` | Input schema | 输入 Schema |
| `detail.field.outputSchema` | Output schema | 输出 Schema |
| `detail.field.currentPackage` | Current package | 当前包 |
| `detail.field.nextPackage` | Next package | 待运行的包 |
| `detail.field.latestRun` | Latest run | 最近运行 |
| `detail.field.packages` | Packages | 版本包 |
| `detail.field.registrations` | Registrations | 注册项 |
| `detail.field.props` | Props | 属性 |
| `detail.field.data` | Data | 数据 |
| `detail.field.source` | Source | 来源 |
| `detail.field.content` | Content | 内容 |
| `detail.field.message` | Message | 消息 |
| `detail.field.messageId` | Message ID | 消息 ID |
| `detail.field.root` | Root | 根节点 |
| `detail.field.pid` | Process ID | 进程 ID |
| `detail.field.type` | Type | 类型 |
| `detail.field.time` | Time | 时间 |
| `detail.field.seq` | Event sequence | 事件序号 |
| `detail.field.turn` | Turn | 轮次 |
| `detail.field.step` | Step | 步骤 |
| `detail.field.callId` | Call ID | 调用 ID |
| `detail.field.agents` | Agents started | 启动智能体数 |
| `detail.field.result` | Result | 结果 |
| `detail.field.parent` | Parent | 父级 |
| `detail.field.exitCode` | Exit code | 退出码 |
| `detail.field.signal` | Signal | 信号 |
| `detail.field.previousStatus` | Previous status | 中断前状态 |
| `detail.field.agent` | Agent ID | 智能体 ID |
| `detail.field.agentName` | Agent name | 智能体名称 |
| `detail.field.agentDescription` | Agent task description | 智能体任务描述 |
| `detail.field.job` | Job ID | 任务 ID |
| `detail.field.task` | Task | 任务内容 |
| `detail.field.processGroup` | Process group | 进程组 |
| `detail.field.availability` | Availability | 可用状态 |
| `detail.field.bestMatch` | Best match | 最相关事件 |
| `detail.field.target` | Target event | 目标事件 |
| `detail.field.surface` | Record status | 记录状态 |
| `detail.agents.count` | {count} agents | {count} 个智能体 |
| `detail.jobs.count` | {count} background jobs | {count} 个后台任务 |
| `detail.terminals.count` | {count} terminals | {count} 个终端 |
| `detail.tasks.count` | {count} team tasks | {count} 个团队任务 |
| `detail.tasks.nextPage` | More tasks available; next cursor is {cursor} | 后面还有任务；下一页位置为 {cursor} |
| `detail.locations.count` | {count} locations | {count} 个位置 |
| `detail.location` | Line {line}, column {column} | 第 {line} 行，第 {column} 列 |
| `detail.receipt.delivered` | Message delivered | 消息已送达 |
| `detail.receipt.interrupt` | Interrupt requested | 已请求中断 |
| `detail.receipt.started` | Started | 已启动 |
| `detail.receipt.cancel` | Cancellation requested | 已请求取消 |
| `detail.receipt.alreadyFinished` | Already finished | 任务已结束 |
| `detail.receipt.signal` | Signal delivered | 信号已发送 |
| `detail.receipt.closed` | Closed | 已关闭 |
| `detail.receipt.closing` | Closing | 关闭中 |
| `detail.wait.noProgress` | No active subagents | 没有正在运行的子智能体 |
| `detail.wait.title` | Wait result | 等待结果 |
| `detail.wait.timeout` | Wait timed out | 等待已超时 |
| `detail.wait.ended` | Wait ended | 等待已结束 |
| `detail.agent.reply` | Agent response | 智能体回复 |
| `detail.models.title` | Available models | 可用模型 |
| `detail.output.lines` | Lines {begin}–{end} of {total} | 第 {begin}–{end} 行，共 {total} 行 |
| `detail.output.truncated` | Output truncated | 输出已截断 |
| `detail.providers.count` | {count} inspect providers | {count} 个检查提供方 |
| `detail.plugins.count` | {count} dynamic plugins | {count} 个动态插件 |
| `detail.workflow.script` | Workflow script | 工作流脚本 |
| `detail.ralph.reportedComplete` | Worker reported completion | 智能体报告完成 |
| `detail.ralph.reportedBlocker` | Worker reported a blocker | 智能体报告受阻 |
| `detail.ralph.limit` | Round limit reached | 已达到轮次上限 |
| `detail.report.nextSteps` | Remaining work | 待完成事项 |
| `detail.trace.replacedBy` | Replaced by | 被替换为 |
| `detail.trace.replacementChain` | Replacement chain | 替换链 |
| `detail.trace.replaces` | Replaced events | 替换的事件 |
| `detail.trace.sources` | Source events | 引用来源 |
| `detail.trace.derived` | Derived events | 派生事件 |
| `detail.trace.ancestors` | Ancestor sessions | 祖先会话 |
| `detail.trace.descendants` | Descendant sessions | 后代会话 |
| `detail.matches.count` | {count} matches | {count} 条匹配 |
| `detail.matches.capped` | Result limit reached; narrow the search for more | 已达到结果上限，可缩小搜索范围 |
| `detail.event.neighbors` | Surrounding events | 前后事件 |
| `todo.completed` | {done}/{total} completed | {done}/{total} 已完成 |
| `command.attachmentsUnsupported` | /{command} does not accept attachments; remove them first | /{command} 不接受附件，请先移除附件 |
| `ask.rowTitle` | Ask question | 提问 |
| `ask.waiting` | waiting | 等待回答 |
| `ask.pending` | continued; answer still available | 已继续工作，仍可回答 |
| `ask.pendingDetail` | These pending questions remain answerable from the composer. | 等待中的问题仍可在输入框中回答 |
| `ask.reopen` | Answer | 回答 |
| `ask.review` | View answers | 查看回答 |
| `ask.closed` | closed | 已结束 |
| `ask.closedDetail` | This question is closed; its outcome is in the conversation below. | 该问题已结束，结果见下方对话 |
| `ask.cancelled` | cancelled | 已取消 |
| `ask.cancelledDetail` | This question set was cancelled before answers were submitted. | 本轮已取消，未提交回答 |
| `ask.interrupted` | interrupted | 已中断 |
| `ask.interruptedDetail` | This question set was interrupted before answers were submitted. | 本轮已中断，未提交回答 |
| `ask.answered` | {answered}/{total} answered | {answered}/{total} 已回答 |
| `ask.skipped` | Not answered | 未回答 |
| `bash.running` | Running | 运行中 |
| `bash.failed` | Failed | 失败 |
| `bash.stopped` | Stopped | 已停止 |
| `row.running` | Running | 运行中 |
| `row.preparing` | Preparing tool call | 正在准备调用 |
| `row.failed` | Failed | 失败 |
| `row.stopped` | Stopped | 已停止 |
| `row.commandArguments` | Command arguments | 命令参数 |
| `row.input` | IN | 输入 |
| `row.output` | OUT | 输出 |
| `row.inspect` | Inspect | 查看 |
| `row.imageSize` | {width}x{height}px, {bytes} bytes | {width}x{height}px，{bytes} 字节 |
| `row.imageSizeDownscaled` | {width}x{height}px (downscaled from {originalWidth}x{originalHeight}px), {bytes} bytes | {width}x{height}px（由 {originalWidth}x{originalHeight}px 缩小），{bytes} 字节 |
| `tool.title.search` | Search | 搜索 |
| `tool.title.read` | Read | 读取 |
| `tool.title.bash` | Bash | 运行命令 |
| `tool.title.write` | Write | 写入 |
| `tool.title.edit` | Edit | 编辑 |
| `tool.title.applyPatch` | Edit | 编辑 |
| `tool.title.code` | Code | 代码 |
| `tool.title.generic` | Tool call | 工具调用 |
| `tool.title.inspect` | Query Cordis environment | 查询 Cordis 环境 |
| `tool.title.runCordis` | Run Cordis Plugin | 运行 Cordis 插件 |
| `tool.title.stopCordis` | Stop Cordis Plugin | 停止 Cordis 插件 |
| `tool.title.removeCordis` | Remove Cordis Plugin | 移除 Cordis 插件 |
| `tool.title.pwsh` | Pwsh | 运行命令 |
| `tool.title.readImage` | Read image | 读取图片 |
| `tool.title.officeRender` | Render document | 渲染文档 |
| `tool.title.officeConvert` | Convert document | 转换文档 |
| `tool.title.officeRecalculate` | Recalculate workbook | 重算工作簿 |
| `tool.title.grep` | Grep | 搜索文件内容 |
| `tool.title.glob` | Glob | 查找文件 |
| `tool.title.webSearch` | Search | 网页搜索 |
| `tool.title.webFetch` | Fetch | 网页获取 |
| `tool.webFetch.failure.dns` | Couldn't resolve the host name. Check your network, proxy, or DNS settings. | 无法解析域名，请检查网络、代理或 DNS 设置 |
| `tool.webFetch.failure.refused` | Connection refused. Check the address, port, or proxy. | 连接被拒绝，请检查地址、端口或代理 |
| `tool.webFetch.failure.connectionTimeout` | Connection timed out. Check your network or proxy, then retry. | 连接超时，请检查网络或代理后重试 |
| `tool.webFetch.failure.certificate` | Certificate verification failed. Check the system clock, proxy, or certificates. | 安全证书校验失败，请检查系统时间、代理或证书配置 |
| `tool.webFetch.failure.interrupted` | Connection interrupted. Try again later. | 连接中断，请稍后重试 |
| `tool.webFetch.failure.unreachable` | Network or host unreachable. Check your network connection or proxy. | 网络或主机不可达，请检查网络连接或代理 |
| `tool.webFetch.failure.network` | Network request failed. See the output for details. | 网络请求失败，详情见输出 |
| `tool.autoReviewRejected` | Rejected by Auto review | Auto review 已拒绝 |
| `tool.autoReviewNotExecuted` | Tool was not executed. Reason: {reason} | 工具未执行。原因：{reason} |
| `tool.autoReviewReasonFallback` | Auto review did not authorize this action | Auto review 未授权此次操作 |
| `diff.collapseAria` | Collapse diff | 收起差异 |
| `diff.expandAria` | Expand {count} more diff lines | 展开其余 {count} 行差异 |
| `diff.expandRest` | … {count} more lines | … 其余 {count} 行 |
| `read.window` | Showing {shown} of {total} lines | 显示 {shown} / {total} 行 |
| `read.collapseAria` | Collapse content | 收起内容 |
| `read.expandAria` | Expand {count} more lines | 展开其余 {count} 行 |
| `read.expandRest` | … {count} more lines | … 其余 {count} 行 |
| `search.paths` | {shown} paths | {shown} 个路径 |
| `search.paths.truncated` | Showing {shown} of {total} paths | 显示 {shown} / 共 {total} 个路径 |
| `search.matches` | {shown} matches · {files} files | {shown} 处匹配 · {files} 个文件 |
| `search.matches.truncated` | Showing {shown} of {total} matches · {files} files | 显示 {shown} / 共 {total} 处匹配 · {files} 个文件 |
| `search.noResults` | No results | 无结果 |
| `search.collapseAria` | Collapse results | 收起结果 |
| `search.expandAria` | Expand {count} more result lines | 展开其余 {count} 行结果 |
| `search.expandRest` | … {count} more lines | … 其余 {count} 行 |
| `web.noResults` | No results found | 未找到结果 |
| `web.sourcesTruncated` | Source list truncated | 来源列表已截断 |
| `web.http` | HTTP | HTTP |
| `web.contentTruncated` | Content truncated | 内容已截断 |
| `details.running` | Running… | 运行中… |
| `queue.count` | {n} queued messages | {n} 条排队消息 |
| `queue.sending` | Sending… | 发送中… |
| `queue.image` | Queued message image | 排队消息图片 |
| `queue.file` | Queued file {name} | 排队文件 {name} |
| `queue.edit` | Edit queued message | 编辑排队消息 |
| `queue.edit.unsupported` | Contains non-text content; editing is not supported yet | 包含非文本内容，暂不支持编辑 |
| `queue.save` | Save queued message | 保存排队消息 |
| `queue.cancelEdit` | Cancel editing | 取消编辑 |
| `queue.remove` | Remove queued message | 删除排队消息 |
| `queue.steer` | Steer queued message | 插话发送 |
| `queue.steer.unavailable` | Steering is available only while the agent is running | 仅运行中可插话发送 |
| `error.sessionInUse` | This session is already in use, possibly by another running DSH instance (such as dsh web or the desktop app). Quit other running DSH instances and try again. | 当前会话已被占用，可能是其他正在运行的 DSH 导致的（如其他 dsh web、桌面端），请退出其他正在运行的 DSH 后重试。 |
| `queue.editFailed` | Edit failed: this message may have already started sending. | 编辑失败：这条消息可能已经开始发送。 |
| `queue.removeFailed` | Removal failed: this message may have already started sending. | 删除失败：这条消息可能已经开始发送。 |
| `queue.steerFailed` | Steering failed. Try again. | 插话发送失败，请重试。 |
| `terminal.signal` | signal {signal} | 信号 {signal} |
| `terminal.exitCode` | exit code {code} | 退出码 {code} |
| `terminal.noExitCode` | no exit code | 未正常退出 |
| `terminal.commandLine` | Command line {n} | 命令第 {n} 行 |
| `terminal.running` | Running | 运行中 |
| `terminal.failed` | Failed | 失败 |
| `terminal.done` | Done | 已完成 |
| `terminal.noOutput` | No output | 无输出 |
| `terminal.collapseAria` | Collapse output | 收起输出 |
| `terminal.expandAria` | Expand the remaining {n} output lines | 展开其余 {n} 行输出 |
| `terminal.expandRest` | … {n} more lines | … 其余 {n} 行 |
| `terminal.sendInput` | (send input) | （发送输入） |
| `terminal.session` | Terminal {sessionId} | 终端 {sessionId} |

## ui-creation-recommendations (`packages/client/ui-creation-recommendations/src/client/locales.ts`, 52 keys)

| Key | en | zh |
|---|---|---|
| `heading` | Personalized pages | 个性化页面 |
| `location` | Add to | 添加到 |
| `creationInfo` | How creation works and token usage | 创建方式与 token 消耗 |
| `creationMethod` | Creator mode builds a new page you can remove at any time. | 用创造模式制作新页面，可随时移除 |
| `creationCost` | Creation may take a while and use a large number of tokens. | 创建可能耗时较长，并消耗大量 token |
| `creationBackground` | Click Create to start in the background. You can keep chatting here. | 点击「创建」后在后台运行，你可以继续聊天 |
| `initialContent` | Starts with | 预填内容 |
| `expandContent` | View all content | 展开内容 |
| `collapseContent` | Collapse content | 收起内容 |
| `sidebar-right` | Right sidebar | 右侧栏 |
| `page` | Session tab | 会话 Tab |
| `sidebar-left` | Global page | 全局页面 |
| `custom` | Write your own | 自行撰写 |
| `sidebar-rightHint` | View alongside this conversation | 在当前会话旁查看 |
| `pageHint` | Open beside Chat and Trajectory | 与「对话」「轨迹」并列 |
| `sidebar-leftHint` | Open from the left sidebar | 从左侧入口打开 |
| `customHint` | Describe where you want it | 描述你希望放在哪里 |
| `customLabel` | Where should it appear? | 你希望放在哪里？ |
| `customPlaceholder` | For example, a left sidebar entry that opens a full-page calendar | 例如：在左侧加一个入口，打开全屏日历 |
| `create` | Create | 创建 |
| `starting` | Starting… | 开始创建… |
| `dismiss` | Not now | 暂不需要 |
| `retry` | Create again | 重新创建 |
| `undo` | Undo | 撤销 |
| `restore` | Restore | 恢复 |
| `restoring` | Restoring… | 恢复中… |
| `dismissed` | Dismissed | 已忽略 |
| `creating` | Creating in the background | 正在后台创建 |
| `cancel` | Cancel creation | 取消创建 |
| `cancelling` | Cancelling… | 正在取消… |
| `installing` | Installing… | 正在安装… |
| `sourceRetained` | Undo keeps the source files in the original workspace’s .dsh-created-plugins/ folder. | 撤销后，源码仍保留在原工作区的 .dsh-created-plugins/ 文件夹中 |
| `installed` | Installed | 已安装 |
| `kept` | Kept | 已保留 |
| `removed` | Removed | 已移除 |
| `failed` | Creation failed. Try again. | 创建失败，可重试 |
| `interrupted` | Creation interrupted. Try again. | 创建中断，可重试 |
| `unconfirmed` | Result unconfirmed. Retry to check. | 结果待确认，请重试 |
| `invalid-location` | Choose a location or describe it in up to 1,000 characters. | 请选择位置，或填写不超过 1,000 字的位置说明 |
| `restart-required` | The change is saved. Restart DSH to apply it. | 变更已保存，重启 DSH 后生效 |
| `overridden` | Another configuration overrides this change. | 其他配置覆盖了本次变更 |
| `cancelled` | Cancelled | 已取消 |
| `applicationFailed` | The last change did not apply. Check Plugins. | 上一步更改未生效，请到插件页查看 |
| `applicationCancelled` | The last change was cancelled. | 上一步更改已取消 |
| `transport` | Could not confirm the result. Reconnect and check the card before retrying. | 暂时无法确认结果，请重新连接并查看卡片状态后再重试 |
| `unknown` | This recommendation is no longer available. | 这条推荐已不可用 |
| `unavailable` | This action is unavailable. Check the plugin in Plugins. | 暂时无法执行，请到插件页面查看 |
| `access-denied` | This connection cannot change plugins. | 当前连接没有修改插件的权限 |
| `not-live-root` | Open the original conversation to use this card. | 请打开原会话后使用这张卡片 |
| `closing` | The creation plugin is stopping. Try again after it reloads. | 创建插件正在停止，请等待重新加载后再试 |
| `read-only` | This Session is read-only. Switch the permission preset to create pages. | 当前会话为只读模式，创建页面需要切换权限预设 |
| `source-missing` | The page files are gone. Ask for a new proposal. | 页面文件已不在，需要重新提案 |

## ui-deliverables (`packages/client/ui-deliverables/src/client/locales.ts`, 57 keys)

| Key | en | zh |
|---|---|---|
| `presented.nativeUnavailable` | This file has no available Host path. Preview it in the sidebar. | 此文件没有可用的主机路径，请在侧边栏预览 |
| `presented.revealError` | Could not show in file manager. Try again. | 无法在文件管理器中显示，请重试 |
| `presented.directoryError` | Could not open containing folder. Try again. | 无法打开所在文件夹，请重试 |
| `presented.directoryOpening` | Opening containing folder… | 正在打开所在文件夹… |
| `presented.revealing` | Showing in file manager… | 正在文件管理器中显示… |
| `presented.unavailable` | This Host has no desktop available to open files or folders in external apps. Files can still be previewed in the sidebar. | 此主机没有可用的桌面，无法使用外部程序打开文件或文件夹；文件仍可在侧边栏预览 |
| `presented.retry` | Retry | 重试 |
| `presented.hostError` | Could not read the Host desktop information | 无法读取主机桌面信息 |
| `presented.preview` | Preview in sidebar | 在侧边栏预览 |
| `presented.previewButton` | Open {name} in sidebar | 在侧边栏打开 {name} |
| `presented.previewCard` | Preview {name} in sidebar | 在侧边栏预览 {name} |
| `presented.all` | All {count} files | 全部 {count} 个文件 |
| `presented.expandAria` | Show all {count} delivered files | 展开全部 {count} 个交付文件 |
| `presented.collapse` | Collapse | 收起 |
| `presented.collapseAria` | Collapse delivered files | 收起交付文件列表 |
| `presented.opening` | Opening… | 正在打开… |
| `presented.error` | Could not open. Click to retry. | 打开失败，点击重试 |
| `presented.file` | File | 文件 |
| `row.title` | Present files | 交付文件 |
| `row.running` | Delivering | 正在交付 |
| `row.preparing` | Preparing deliverables | 准备交付 |
| `row.ok` | Delivered | 已交付 |
| `row.error` | Delivery failed | 交付失败 |
| `row.stopped` | Interrupted | 已中断 |
| `row.inspect` | Inspect call | 查看调用 |
| `changes.title` | Edited {count} files | 已编辑 {count} 个文件 |
| `changes.singleTitle` | Edited {name} | 已编辑 {name} |
| `changes.added` | +{count} | +{count} |
| `changes.deleted` | -{count} | -{count} |
| `changes.binary` | binary | 二进制 |
| `changes.openReview` | Review this turn’s changes in the sidebar | 在侧边栏查看本轮改动 |
| `changes.all` | All {count} files | 全部 {count} 个文件 |
| `changes.expandAria` | Show all {count} changed files | 展开全部 {count} 个改动文件 |
| `changes.collapse` | Collapse | 收起 |
| `changes.collapseAria` | Collapse changed files | 收起改动文件列表 |
| `changes.oversized` | too large | 过大 |
| `changes.viewDiff` | View changes to {name} | 查看 {name} 的改动 |
| `review.title` | Review · turn {turn} | 第 {turn} 轮改动 |
| `review.selectFile` | Choose the file to review | 选择要查看的文件 |
| `review.split` | Switch to split view | 切换为左右对比 |
| `review.unified` | Switch to unified view | 切换为单栏对比 |
| `review.splitAria` | Split view | 左右对比 |
| `review.wrap` | Enable line wrap | 开启自动换行 |
| `review.nowrap` | Disable line wrap | 关闭自动换行 |
| `review.wrapAria` | Line wrap | 自动换行 |
| `review.openFile` | Open the whole file in the sidebar | 在侧边栏打开整个文件 |
| `review.openFileAria` | Open {name} in sidebar | 在侧边栏打开 {name} |
| `diff.loading` | Reading changes… | 正在读取改动… |
| `diff.missing` | The contents of this turn’s changes are no longer available | 这轮改动的内容已不可用 |
| `diff.error` | Could not read the changes | 无法读取改动 |
| `diff.binary` | Binary file; changes cannot be shown | 二进制文件，无法显示改动 |
| `diff.oversized` | File too large; changes cannot be shown | 文件过大，无法显示改动 |
| `diff.created` | Created in this turn | 本轮新建的文件 |
| `diff.deleted` | Deleted in this turn | 本轮删除的文件 |
| `diff.unchanged` | Both sides hold the same lines | 两侧内容相同 |
| `diff.coarse` | Line comparison timed out; shown as a whole-file replacement | 逐行对比超时，按整个文件替换显示 |
| `diff.truncated` | Showing the first {count} lines | 只显示前 {count} 行 |

## ui-entry-customization (`packages/client/ui-entry-customization/src/client/locales.ts`, 7 keys)

| Key | en | zh |
|---|---|---|
| `pinTooltip` | Pin to left sidebar | 固定到左侧栏 |
| `pin` | Pin {name} to sidebar | 将{name}固定到侧边栏 |
| `install` | Browse other plugins | 浏览更多插件 |
| `create` | Create your plugin | 创建你的插件 |
| `createPrompt.sidebar` | Create a DSH plugin with a left sidebar entry. | 创建一个带左侧栏入口的 DSH 插件。 |
| `createPrompt.conversation` | Create a DSH conversation view plugin. | 创建一个 DSH 会话视图插件。 |
| `createPrompt.rightbar` | Create a DSH plugin with a right sidebar entry. | 创建一个带右侧栏入口的 DSH 插件。 |

## ui-file-actions (`packages/client/ui-file-actions/src/client/locales.ts`, 12 keys)

| Key | en | zh |
|---|---|---|
| `menu.finder` | Show in Finder | 在 Finder 显示 |
| `menu.reveal` | Show in folder | 在文件夹显示 |
| `menu.saveAs` | Save as… | 另存为… |
| `menu.copied` | Copied | 已复制 |
| `menu.copyImage` | Copy image | 复制图片 |
| `menu.download` | Download | 下载 |
| `menu.saveFailed` | Could not save. Check the source and destination, then retry. | 无法保存文件，请检查源文件和目标位置后重试 |
| `menu.copyFailed` | Could not copy. Check that the content is available, then retry. | 无法复制，请检查内容是否可用后重试 |
| `menu.saved` | Saved | 已保存 |
| `menu.downloadStarted` | Download started | 已开始下载 |
| `menu.downloaded` | Download complete | 下载完成 |
| `path.revealError` | Could not show the file location. Try again. | 无法显示文件位置，请重试 |

## ui-file-drag (`packages/client/ui-file-drag/src/client/locales.ts`, 1 keys)

| Key | en | zh |
|---|---|---|
| `failed` | Drag failed. Try again. | 拖放失败，请重试 |

## ui-goal (`packages/client/ui-goal/src/client/locales.ts`, 12 keys)

| Key | en | zh |
|---|---|---|
| `phase.active` | Ongoing Goal | 进行中的目标 |
| `phase.active.disarmed` | Inactive Goal | 待继续的目标 |
| `phase.paused` | Paused Goal | 已暂停的目标 |
| `phase.blocked` | Blocked Goal | 受阻的目标 |
| `objective.aria` | Goal objective | 目标内容 |
| `commandInput.aria` | Command input | 指令输入 |
| `action.save` | Save goal | 保存目标 |
| `action.cancel` | Cancel edit | 取消编辑 |
| `action.pause` | Pause goal | 暂停目标 |
| `action.resume` | Resume goal | 恢复目标 |
| `action.edit` | Edit goal | 编辑目标 |
| `action.clear` | Clear goal | 清除目标 |

## ui-input-trigger (`packages/client/ui-input-trigger/src/client/locales.ts`, 9 keys)

| Key | en | zh |
|---|---|---|
| `command` | Commands | 指令 |
| `skill` | Skills | 技能 |
| `subagent` | Subagents | 子智能体 |
| `loading` | Loading… | 正在加载… |
| `drill.aria` | Browse folder | 进入目录 |
| `drill.hint` | Browse folder | 进入目录 |
| `drill.key` | Tab | Tab |
| `crumbs.aria` | Folder navigation | 目录导航 |
| `suggestions.aria` | Trigger suggestions | 触发候选建议 |

## ui-jobs (`packages/client/ui-jobs/src/client/locales.ts`, 40 keys)

| Key | en | zh |
|---|---|---|
| `list.aria` | Background jobs | 后台任务 |
| `indicator.running` | Background jobs running: {count} | {count} 个后台任务运行中 |
| `section.settledCount` | Finished {count} | 已结束 {count} |
| `section.clear` | Clear | 清空 |
| `live.more` | Show {count} more running | 显示其余 {count} 个运行中 |
| `live.foldName` | {label} (running background jobs) | {label}（运行中的后台任务） |
| `settled.more` | Show {count} more finished | 显示其余 {count} 个已结束 |
| `settled.foldName` | {label} (finished background jobs) | {label}（已结束的后台任务） |
| `fold.less` | Show less | 收起 |
| `row.expandAria` | Show live output of {label} | 展开 {label} 的实时输出 |
| `row.collapseAria` | Hide live output of {label} | 收起 {label} 的实时输出 |
| `kill.stop` | Stop task | 停止任务 |
| `kill.stopAria` | Stop task {label} | 停止任务 {label} |
| `kill.confirm` | Click again to confirm | 再次点击确认停止 |
| `kill.confirmAction` | Confirm stop | 确认停止 |
| `kill.failed` | Stop failed | 停止失败 |
| `status.running` | running | 运行中 |
| `status.stopping` | stopping | 正在停止 |
| `status.completed` | completed | 已完成 |
| `status.killed` | cancelled | 已取消 |
| `status.failed` | failed | 已失败 |
| `duration.seconds` | {seconds}s | {seconds}秒 |
| `duration.minutes` | {minutes}m {seconds}s | {minutes}分{seconds}秒 |
| `duration.hours` | {hours}h {minutes}m | {hours}小时{minutes}分 |
| `output.gap` | … earlier output dropped … | ……较早的输出已丢弃…… |
| `output.error` | live output stream interrupted: {error} | 实时输出流中断：{error} |
| `terminal.signal` | signal {signal} | 信号 {signal} |
| `terminal.exitCode` | exit {code} | 退出码 {code} |
| `terminal.noExitCode` | no exit code | 未正常退出 |
| `terminal.commandLine` | Command line {n} | 命令第 {n} 行 |
| `terminal.running` | running | 运行中 |
| `terminal.failed` | failed | 已失败 |
| `terminal.done` | done | 已完成 |
| `terminal.copy` | Copy | 复制 |
| `terminal.copied` | Copied | 已复制 |
| `terminal.noOutput` | (no output) | （无输出） |
| `terminal.collapse` | Collapse | 收起 |
| `terminal.collapseAria` | Collapse output | 收起输出 |
| `terminal.expand` | Show {n} more lines | 展开其余 {n} 行 |
| `terminal.expandAria` | Expand {n} collapsed output lines | 展开被折叠的 {n} 行输出 |

## ui-message-feedback (`packages/client/ui-message-feedback/src/client/locales.ts`, 20 keys)

| Key | en | zh |
|---|---|---|
| `action.like` | Good response | 好的回答 |
| `action.likeActive` | Remove rating | 取消标记 |
| `action.dislike` | Bad response | 有问题的回答 |
| `action.dislikeActive` | Remove rating | 取消标记 |
| `dialog.title` | Submit feedback | 提交反馈 |
| `dialog.categories` | Feedback category | 反馈分类 |
| `dialog.detail` | Feedback details | 反馈详情 |
| `dialog.hint` | Add details to help us improve. Your submission will include the current conversation log. | 填写详情以帮助我们改进体验，提交内容会包括当前对话的日志 |
| `category.task-result` | Task result | 任务结果 |
| `category.instruction-following` | Instruction understanding and following | 指令理解与遵循 |
| `category.product-interaction` | Product features and interaction | 产品功能与交互 |
| `category.service-stability` | Stability and speed | 稳定性和速度 |
| `category.resource-cost` | Resource usage and cost | 资源使用与费用 |
| `category.security-privacy-permission` | Security, privacy, and permissions | 安全隐私与权限 |
| `category.other` | Other | 其他 |
| `toast.recorded` | Thanks for your feedback | 感谢你的反馈 |
| `error.conflict` | This feedback changed elsewhere; the latest state is shown | 这条反馈已在别处改动，已显示最新状态 |
| `error.load` | Could not load feedback | 反馈状态加载失败 |
| `error.generic` | Could not save feedback | 反馈保存失败 |
| `error.noteTooLarge` | The description is too long; shorten it and submit again | 描述太长，请缩短后再提交 |

## ui-model-selection (`packages/client/ui-model-selection/src/client/locales.ts`, 23 keys)

| Key | en | zh |
|---|---|---|
| `provider.account` | DeepSeek Account | DeepSeek 账号 |
| `command.label` | Model | 模型 |
| `command.description` | Select the model for this conversation | 选择本会话使用的模型 |
| `option.loadError` | Catalog failed to load: {message} | 目录加载失败：{message} |
| `trigger.fallback` | Select model | 请选择模型 |
| `trigger.loading` | Loading models… | 正在加载模型… |
| `trigger.selectAria` | Select model | 请选择模型 |
| `trigger.aria` | Select model, current {model} | 选择模型，当前 {model} |
| `trigger.ariaEffort` | Select model, current {model}, reasoning effort {effort} | 选择模型，当前 {model}，推理等级 {effort} |
| `menu.aria` | Model and reasoning effort | 模型与推理等级 |
| `menu.model` | Model | 模型 |
| `menu.effort` | Effort | 推理等级 |
| `effort.providerDefault` | Default | Default |
| `status.loading` | Refreshing model list… | 正在刷新模型列表… |
| `error.action` | Model operation failed: {message} | 模型操作失败：{message} |
| `error.sessionInUse` | This session is already in use, possibly by another running DSH instance (such as dsh web or the desktop app). Quit other running DSH instances and try again. | 当前会话已被占用，可能是其他正在运行的 DSH 导致的（如其他 dsh web、桌面端），请退出其他正在运行的 DSH 后重试。 |
| `action.reload` | Reload | 重新加载 |
| `warning.groupLoad` | {name} failed to load: {message} | {name} 加载失败：{message} |
| `search.placeholder` | Search models… | 搜索模型… |
| `search.clear` | Clear search | 清除搜索 |
| `search.empty` | No matching models. | 没有匹配的模型。 |
| `empty.models` | No models available. | 暂无可用模型 |
| `empty.efforts` | This model provides no reasoning effort levels. | 当前模型未提供推理等级。 |

## ui-open-in-app (`packages/client/ui-open-in-app/src/client/locales.ts`, 59 keys)

| Key | en | zh |
|---|---|---|
| `menu.openIn` | Open in | 在应用中打开 |
| `menu.openInSidebar` | Open in sidebar | 在侧边栏打开 |
| `menu.openInFloat` | Open in floating panel | 在浮窗中打开 |
| `menu.finder` | Show in Finder | 在 Finder 中显示 |
| `menu.reveal` | Show in folder | 在文件夹显示 |
| `menu.defaultApp` | Open in default application | 使用默认应用打开 |
| `menu.external` | Open in external browser | 外部浏览器打开 |
| `menu.copyLink` | Copy link address | 复制链接地址 |
| `menu.copyPath` | Copy file path | 复制文件路径 |
| `menu.copyDirectoryPath` | Copy folder path | 复制文件夹路径 |
| `menu.copied` | Copied | 已复制 |
| `menu.copyFailed` | Could not copy. Check that the content is available, then retry. | 无法复制，请检查内容是否可用后重试 |
| `open.title` | Open in {app} | 用 {app} 打开 |
| `path.appDefault` | {app} (default) | {app}（默认） |
| `path.appsError` | Could not load applications | 无法获取应用列表 |
| `shortcut.busy` | Opening workspace | 正在打开工作区 |
| `shortcut.unavailable` | Current workspace or local application unavailable | 当前工作区或本地应用不可用 |
| `open.tooltip` | Open locally | 在本地打开 |
| `path.open` | Open | 打开 |
| `path.more` | More ways to open | 更多打开方式 |
| `path.reveal` | Show file location | 显示文件位置 |
| `path.opened` | Opened on another device | 已在其它设备打开 |
| `path.revealed` | File location shown on another device | 已在其它设备显示文件位置 |
| `path.openError` | Could not open. Try again. | 打开失败，请重试 |
| `path.revealError` | Could not show the file location. Try again. | 无法显示文件位置，请重试 |
| `app.cursor` | Cursor | Cursor |
| `app.vscode` | VS Code | VS Code |
| `app.vscodeinsiders` | VS Code Insiders | VS Code Insiders |
| `app.windsurf` | Windsurf | Windsurf |
| `app.zed` | Zed | Zed |
| `app.sublimetext` | Sublime Text | Sublime Text |
| `app.xcode` | Xcode | Xcode |
| `app.androidstudio` | Android Studio | Android Studio |
| `app.intellij` | IntelliJ IDEA | IntelliJ IDEA |
| `app.pycharm` | PyCharm | PyCharm |
| `app.webstorm` | WebStorm | WebStorm |
| `app.phpstorm` | PhpStorm | PhpStorm |
| `app.goland` | GoLand | GoLand |
| `app.rider` | Rider | Rider |
| `app.rustrover` | RustRover | RustRover |
| `app.fork` | Fork | Fork |
| `app.sourcetree` | Sourcetree | Sourcetree |
| `app.github` | GitHub Desktop | GitHub Desktop |
| `app.tower` | Tower | Tower |
| `app.gitkraken` | GitKraken | GitKraken |
| `app.smartgit` | SmartGit | SmartGit |
| `app.sublimemerge` | Sublime Merge | Sublime Merge |
| `app.ghostty` | Ghostty | Ghostty |
| `app.warp` | Warp | Warp |
| `app.iterm` | iTerm2 | iTerm2 |
| `app.kitty` | kitty | kitty |
| `app.windowsterminal` | Windows Terminal | Windows Terminal |
| `app.gitbash` | Git Bash | Git Bash |
| `app.gnometerminal` | GNOME Terminal | GNOME Terminal |
| `app.konsole` | Konsole | Konsole |
| `app.finder` | Finder | 访达 |
| `app.explorer` | File Explorer | 文件资源管理器 |
| `app.filemanager` | Files | 文件管理器 |
| `app.terminal` | Terminal | 终端 |

## ui-permission-presets (`packages/client/ui-permission-presets/src/client/locales.ts`, 12 keys)

| Key | en | zh |
|---|---|---|
| `title` | Permission | 权限 |
| `description` | Choose the default permission mode for new sessions | 选择新会话的默认权限模式 |
| `loading` | Loading | 加载中 |
| `unavailable` | Unavailable | 不可用 |
| `preset.readOnly` | Read Only | 仅可查看 |
| `preset.workspaceWrite` | Workspace Write | 工作区内修改 |
| `preset.fullAccess` | Full access | 完全权限 |
| `confirm.title` | Enable Full access? | 确认启用完全权限？ |
| `confirm.description` | Full access lets new sessions reduce confirmation steps and perform more actions directly, including sensitive operations, file changes, or external commands. Only use it when you trust subsequent tasks. | 启用完全权限后，新会话将减少确认步骤，并且可以直接执行更多操作，包括敏感操作、文件修改或外部命令。仅建议在你信任后续任务时使用。 |
| `confirm.acknowledge` | I understand the risks and want to continue | 我已了解风险，并愿意继续 |
| `confirm.cancel` | Cancel | 取消 |
| `confirm.enable` | Enable Full access | 启用完全权限 |

## ui-plan (`packages/client/ui-plan/src/client/locales.ts`, 16 keys)

| Key | en | zh |
|---|---|---|
| `chip.label` | Plan | 计划 |
| `preview.title` | Plan | 计划 |
| `preview.document` | Plan · Markdown | 计划 · Markdown |
| `preview.action` | Open | 打开 |
| `preview.open` | Open plan in sidebar | 在侧边栏打开计划 |
| `preview.full` | View full plan | 查看全文 |
| `preview.openNamed` | Open plan: {title} | 打开计划：{title} |
| `preview.loading` | Loading plan… | 正在读取计划… |
| `preview.failed` | Could not load plan | 无法读取计划 |
| `preview.invalidAddress` | Invalid plan address | 计划地址无效 |
| `preview.notFound` | This plan was not found | 未找到这份计划 |
| `preview.unavailable` | Plan preview is unavailable | 计划预览不可用 |
| `preview.expired` | This temporary plan preview has expired. Reopen it from the pending review card. | 临时计划预览已失效，请从仍在等待审批的卡片重新打开。 |
| `chip.on.aria` | Plan mode on, press to turn off | 计划模式已开启，按下关闭 |
| `chip.on.title` | Plan mode on — click to turn off (/plan off) | 计划模式已开启 — 点击关闭（/plan off） |
| `chip.exitFailed` | Failed to exit plan mode | 退出计划模式失败 |

## ui-plugin-manager (`packages/client/ui-plugin-manager/src/client/locales.ts`, 297 keys)

| Key | en | zh |
|---|---|---|
| `panel` | Plugins | 插件 |
| `settingsEntry` | Plugins | 插件管理 |
| `clientSyncing` | Syncing plugins on this page… | 正在同步本页面的插件… |
| `clientSyncFailed` | Some plugins could not sync on this page. Host enablement is unchanged. | 本页面的插件未能完成同步；服务端的启用状态保持不变。 |
| `clientSyncRetry` | Retry this page | 重试本页面同步 |
| `title` | Plugins | 插件 |
| `intro` | Install, enable, and configure plugins | 安装、启用和配置插件 |
| `infoLabel` | About plugins | 插件说明 |
| `infoDescription` | Configure official plugins, and install, manage, and configure other plugins here. | 在这里配置官方插件，安装、管理和配置其他插件。 |
| `loading` | Reading plugins… | 正在读取插件… |
| `error` | Could not read all plugins, possibly due to a network problem | 可能由于网络问题，无法读取全部插件 |
| `unavailable` | This deployment runs without a manageable profile, so plugins cannot be installed or switched here. | 本部署没有可管理的 profile，无法安装或启停插件。 |
| `retry` | Retry | 重试 |
| `refresh` | Refresh | 刷新 |
| `refreshError` | Refresh failed. Please try again. | 刷新失败，请重试 |
| `empty` | No plugins are installed yet. | 还没有安装任何插件。 |
| `addPlugin` | Add plugin | 添加插件 |
| `chooseAddMethod` | Choose how to add a plugin | 选择添加插件方式 |
| `installExisting` | Install a third-party plugin | 安装第三方插件 |
| `installExistingDescription` | Supports npm packages, Git repositories, and local directories | 支持 npm 包、Git 仓库和本地目录 |
| `restartNotice` | Restart DSH to apply the change. {reason} | 请重启 DSH 使更改生效。{reason} |
| `restartReasonNoHmr` | This profile applies changes only at startup. | 这个 profile 只在启动时应用更改。 |
| `restartReasonPackageMoved` | An installed package now resolves to another directory, or the change replaces a package the DSH installation provides. Uninstall a package before installing it from another location. | 已安装的插件包解析到了另一个目录，或者更改替换了 DSH 安装自带的包。从其他位置安装前请先卸载。 |
| `restartReasonHostModule` | The change reaches modules DSH itself loaded. | 更改涉及 DSH 自身已加载的模块。 |
| `restartReasonUnmanagedPlugin` | The change reaches a plugin running outside the plugin list. | 更改涉及一个不受插件列表管理的插件。 |
| `restartReasonModuleComparison` | DSH could not compare the loaded plugins with their files. | DSH 无法将已加载的插件与磁盘上的文件进行比较。 |
| `overriddenNotice` | {name} was saved, but a higher-priority configuration overrides it, so it is not in effect | {name} 已保存，但被更高优先级的配置覆盖，当前未生效 |
| `bundlesTitle` | Installed plugins | 已安装插件 |
| `basicTitle` | Built-in plugin settings | 内置插件配置 |
| `extensionsTitle` | Experimental plugins | 实验性插件 |
| `moreTitle` | Experimental plugins | 实验性插件 |
| `moreAction` | More | 更多 |
| `tabsLabel` | Plugin views | 插件视图 |
| `installedTab` | Installed | 已安装 |
| `statusProblem` | Problem | 异常 |
| `statusNotRunning` | Not running | 未运行 |
| `statusBeta` | Experimental | 实验性 |
| `reasonLabel` | Reason | 原因 |
| `metadataError` | Package metadata error: {error} | 包元信息错误：{error} |
| `versionTag` | v{version} | v{version} |
| `partsLabel` | Components | 包含的组件 |
| `sourceTitle` | Source | 来源信息 |
| `sourceSpec` | Code source | 代码来源 |
| `sourceBuiltIn` | Built in | 内置 |
| `sourceVersion` | Current version | 当前版本 |
| `partsEmpty` | This plugin pack contains no components. | 这个插件包不包含任何组件。 |
| `partsCountTotal` | {count} total | 共 {count} 个 |
| `partsCountRunning` | {count} running | {count} 运行中 |
| `partsCountOff` | {count} off | {count} 已停用 |
| `partOff` | Off | 已关闭 |
| `partsCountFailed` | {count} failed | {count} 异常 |
| `partsFilter` | Filter components | 筛选组件 |
| `partsFilterEmpty` | No component matches. | 没有匹配的组件。 |
| `partToggle` | Enable component {name} | 启用组件 {name} |
| `rowPhasePending` | Waiting for dependencies | 等待依赖 |
| `rowPhaseLoading` | Loading | 加载中 |
| `rowPhaseActive` | Running | 运行中 |
| `rowPhaseFailed` | Problem | 异常 |
| `rowPhaseUnloading` | Unloading | 卸载中 |
| `enableToggle` | Enable {name} | 启用 {name} |
| `applyingChange` | Applying changes to {name} | 正在应用 {name} 的更改 |
| `openDetail` | View {name} | 查看 {name} |
| `backToList` | Back to plugins | 返回插件 |
| `crumbRoot` | Plugins | 插件 |
| `backToPackage` | Back to {name} | 返回 {name} |
| `configureRow` | Configure {name} | 配置 {name} |
| `rowStateIdle` | Not running | 未运行 |
| `uninstall` | Uninstall | 卸载 |
| `uninstallLabel` | Uninstall {name} | 卸载 {name} |
| `installTitle` | Add plugin | 添加插件 |
| `installDescription` | Enter the plugin's package name, GitHub repository address, or local directory path. | 输入插件的包名、GitHub 仓库地址或本地目录路径。 |
| `installSpecLabel` | Package name or address | 包名或地址 |
| `installSpecPlaceholder` | for example dsh-plugin-whale-pet | 例如 dsh-plugin-whale-pet |
| `installGuideToggle` | Install guide and examples | 插件安装引导和示例 |
| `installGuideHide` | Hide the guide | 收起引导 |
| `installGuideIdTitle` | Enter the plugin's npm package name | 填入插件 npm 包名 |
| `installGuideIdExample` | dsh-plugin-whale-pet | dsh-plugin-whale-pet |
| `installGuideIdHint` | The plugin package name is the npm package name (like dsh-xxx or @author/plugin): the part after dsh plugin add or pnpm add in a community plugin's README install command. | 插件包名即 npm 包名（如 dsh-xxx 或 @作者/插件名），社区插件的 README 安装命令中 dsh plugin add 或 pnpm add 之后的部分。 |
| `installGuideExampleLabel` | Example:  | 示例： |
| `installGitTemplateHint` | Replace this with the actual Git repository address. | 请替换为实际的 Git 仓库地址 |
| `installPathTemplateHint` | Replace this with the actual path to your local plugin directory. | 请替换为本机插件目录的实际路径 |
| `installGuideFill` | Use example | 填入示例 |
| `installGuideFillAria` | Use the example {example} | 填入示例 {example} |
| `installGuideSafety` | Install only plugins you trust: they run with your permissions and can damage DeepSeek Harness or leak your data. | 请确认插件来源可信。插件在本机以你的权限运行，来源不明的插件可能损坏 DeepSeek Harness，或读取和泄露你的数据。 |
| `installUpgradeNotice` | On-demand official plugins offer Update when their version differs from DSH. To update other plugins, uninstall and reinstall them. | 按需安装的官方插件会在版本与 DSH 不同时提供“更新”。其他插件请先卸载再安装新版。 |
| `registryToggle` | Registry | 安装源 |
| `registryLegend` | The npm registry the plugin is downloaded from | 从哪个 npm 源下载插件 |
| `registryDefault` | Default registry | 默认安装源 |
| `registryOfficial` | Official npm registry | npm 官方源 |
| `registryNpmmirror` | Mainland China mirror | 中国大陆镜像源 |
| `registryCustom` | Custom address | 自定义地址 |
| `registryCustomPlaceholder` | https://npm.example.com/ | https://npm.example.com/ |
| `registryCustomHint` | Enter an internal or private npm registry address starting with http:// or https://. If it requires a login, store the credentials in ~/.npmrc on this machine. | 填写内网或私有 npm 源地址，以 http:// 或 https:// 开头。若为需要登录的源，请把凭据放在本机的 ~/.npmrc 里。 |
| `registryCustomInvalid` | Enter an address starting with http:// or https:// | 请输入以 http:// 或 https:// 开头的地址 |
| `registryListSeparator` | ,  | 、 |
| `sentenceSeparator` |   |  |
| `installRun` | Install | 安装 |
| `installChecking` | Checking… | 正在检查… |
| `installConfirmedTitle` | Install plugin | 安装插件 |
| `installConfirmedRefused` | This plugin cannot be installed | 无法安装此插件 |
| `installProblemInvalid` | This is not a package name or address that can be installed: {reason} | 无法识别这个包名或地址：{reason} |
| `installProblemInstalled` | This plugin is already installed. To upgrade it, uninstall it and install it again | 该插件已安装。如需升级，请卸载后重新安装 |
| `installProblemShipped` | This plugin ships with DSH; upgrading DSH updates it | 该插件随 DSH 提供，升级 DSH 即可获得新版本 |
| `installBundledTitle` | This plugin ships with DSH | 插件已随 DSH 提供 |
| `installBundledDescription` | Enable it without downloading another copy | 无需下载，启用即可使用 |
| `installProblemNotFound` | No such plugin was found | 未找到相关插件 |
| `installProblemNotPackage` | The path does not exist or is not a valid plugin package | 该路径不存在或不是有效的插件包 |
| `installProblemNotBundle` | This package declares no bundle, so it cannot be installed as a plugin: {reason} | 这个包没有声明组合包，无法作为插件安装：{reason} |
| `installProblemNetwork` | The plugin registry could not be reached; check the network and try again | 无法连接插件源，请检查网络后重试 |
| `installProblemNetworkAll` | No registry could be reached (tried: {registries}); check the network or proxy settings, or change the registry | 所有安装源都无法连接（已尝试：{registries}），请检查网络或代理设置，或更换安装源 |
| `installProblemUnknown` | The plugin could not be looked up: {reason} | 无法获取插件信息：{reason} |
| `installingTitle` | Installing the plugin… | 插件安装中… |
| `installedTitle` | Installed | 已安装 |
| `statusNotInstalled` | Not installed | 未安装 |
| `statusMissingFiles` | Package unavailable | 包不可用 |
| `statusUpdateAvailable` | Update available | 可更新 |
| `sourceNotInstalled` | Not installed | 未安装 |
| `sourceTargetSpec` | Source for this DSH | 当前 DSH 对应来源 |
| `sourceTargetVersion` | Version for this DSH | 当前 DSH 对应版本 |
| `update` | Update | 更新 |
| `updateLabel` | Update {name} | 更新 {name} |
| `versionsTitle` | Versions | 版本 |
| `versionsRecheck` | Check again | 重新检查 |
| `versionsChecking` | Checking for updates | 正在检查更新 |
| `versionsAvailable` | Update to {version} available | 可更新到 {version} |
| `versionsPublished` | Published {date} | 发布于 {date} |
| `versionsLatest` | Up to date | 已是最新版本 |
| `versionsCheckedAt` | Last checked at {time} | 上次检查于 {time} |
| `versionsBlocked` | Newer versions need a DSH update | 新版本需要更新 DSH |
| `versionsBlockedDetail` | {version} needs {peers}; this DSH is {runtime} | {version} 需要 {peers}，当前 DSH 为 {runtime} |
| `versionsNoneInstallable` | No newer version to install directly | 没有可直接安装的新版本 |
| `versionsNoneInstallableDetail` | The newer versions are deprecated, prereleases, or declare no bundle. Expand to see them | 新版本已弃用、为预发布版本或没有声明组合包，展开查看 |
| `versionsFailedNetwork` | Could not reach the registry | 无法连接安装源 |
| `versionsFailedOther` | Could not check for updates | 无法检查更新 |
| `versionsDetails` | Details | 详情 |
| `versionsNewerCount` | {count} newer | {count} 个新版本 |
| `versionsCollapse` | Collapse | 收起 |
| `versionsInstalledTag` | Installed | 已安装 |
| `versionsPrereleaseTag` | Prerelease | 预发布 |
| `versionsDeprecatedTag` | Deprecated | 已弃用 |
| `versionsNeedsDsh` | Needs {peers} | 需要 {peers} |
| `versionsNotBundle` | This version declares no bundle and cannot be installed | 这个版本没有声明组合包，无法安装 |
| `versionsUpdateLabel` | Update to {version} | 更新到 {version} |
| `versionsRegistry` | Registry | 安装源 |
| `versionsCheckedAtLabel` | Checked at | 检查于 |
| `versionsFallbackTag` | Fallback | 备选源 |
| `versionsFallbackHint` | {registry} could not be reached; the list comes from a fallback registry | {registry} 无法连接，版本列表来自备选源 |
| `versionsPrimaryTag` | First | 首选源 |
| `versionsShowPrerelease` | Show prereleases | 显示预发布版本 |
| `versionsOmitted` | {count} more versions newer than the installed one are not listed | 另有 {count} 个比已安装版本新的版本未列出 |
| `versionsProblemNetwork` | Unreachable | 无法连接 |
| `versionsProblemNotFound` | Not found | 未找到 |
| `versionsProblemUnknown` | Failed | 失败 |
| `updatesAvailable` | Updates available: {count} | {count} 个插件可更新 |
| `updatesNone` | All plugins are up to date | 所有插件均为最新版本 |
| `updatesFailed` | Some plugins could not be checked | 部分插件检查更新失败 |
| `updateTitle` | Update {name} | 更新 {name} |
| `updateSource` | Install from | 安装来源 |
| `updateDescription` | The update replaces {from} with {to}; the plugin may stop briefly. If the installation fails, {from} is kept or installed again. | 将从 {from} 更新到 {to}，期间插件可能短暂停止。安装失败时会保留或重新安装 {from}。 |
| `updateRunning` | Updating | 正在更新 |
| `updateStepChecking` | Check {version} | 检查 {version} |
| `updateStepRemoving` | Stop and remove {version} | 停止并移除 {version} |
| `updateStepInstalling` | Install {version} from {source} | 从 {source} 安装 {version} |
| `updateStepRestoring` | Install {version} again | 重新安装 {version} |
| `updateDone` | Updated to {version} | 已更新到 {version} |
| `updateDoneDetail` | The new version is running. | 新版本已经开始运行。 |
| `updateRestart` | {version} installed; it takes effect after a restart | 已安装 {version}，重启后生效 |
| `updateRefused` | Cannot update to {version} | 无法更新到 {version} |
| `updateRemoveFailed` | Could not remove {version} | 无法移除 {version} |
| `updateRestored` | Update failed; restored {version} | 更新失败，已恢复到 {version} |
| `updateRestoredDetail` | {to} failed to install; {from} was installed again. | {to} 安装失败，插件已重新安装 {from}。 |
| `updateKept` | Could not update to {version} | 无法更新到 {version} |
| `updateKeptDetail` | {from} was not removed and stays in use. {reason} | {from} 未被移除，仍在使用。{reason} |
| `updateBroken` | Update failed; the plugin is not installed | 更新失败，插件未安装 |
| `updateBrokenDetail` | {to} failed to install, and installing {from} again failed too. Install {name} again from Add plugin. | {to} 安装失败，重新安装 {from} 也未成功。请从“添加插件”重新安装 {name}。 |
| `updateLost` | The update result is unknown | 无法确认更新结果 |
| `updateLostDetail` | The connection to DSH was interrupted: {reason}. Refresh the plugin list to see the installed version. | 与 DSH 的连接中断：{reason}。刷新插件列表可查看当前版本。 |
| `updateOutput` | Show installation output | 查看安装输出 |
| `updateFinish` | Done | 完成 |
| `installFailedTitle` | The plugin could not be installed | 插件安装失败 |
| `installGithubFailedTitle` | Cannot access GitHub | 无法访问 GitHub |
| `installGithubTimeoutTitle` | GitHub connection timed out | 连接 GitHub 超时 |
| `installGithubFailedDescription` | Try another installation source. | 请尝试其他安装来源。 |
| `installUseGithubMirror` | Use mainland China mirror | 改用国内镜像 |
| `installTryAnotherWay` | Try another way | 试试其他方式 |
| `installPackageLabel` | Plugin package name | 插件包名 |
| `installEdit` | Edit | 编辑 |
| `installEditAria` | Back to editing | 返回编辑 |
| `installCancelAndEdit` | Cancel installation and return to editing | 取消安装并返回编辑 |
| `installApplyingCancellationError` | Cancellation was not confirmed. Installation is being applied; wait for its result. {reason} | 取消请求未得到确认；安装已进入收尾阶段，请等待结果。{reason} |
| `installReconcile` | Check installation status | 核对安装状态 |
| `installUnknownTitle` | Installation result unavailable | 未能获取安装结果 |
| `installUnknownDescription` | The Host has no active installation with this request id. Check the plugin list before trying again. | 后端当前没有此安装任务。请检查插件列表后再尝试安装。 |
| `installResultUnconfirmed` | The installation result was not received. Check installation status. {reason} | 未收到安装结果，请核对安装状态。{reason} |
| `installAwaitingAcceptance` | Waiting for the Host to accept installation. Cancellation will retry automatically after confirmation. | 正在等待后端接收安装任务，收到确认后会自动重试取消。 |
| `installBackgroundUnknown` | Installation result unavailable. Check the plugin list. | 未能获取安装结果，请检查插件列表。 |
| `installCancel` | Cancel install | 取消安装 |
| `installCloseCancels` | Cancel install and close | 取消安装并关闭 |
| `installViewTask` | View installation | 查看安装任务 |
| `installUnconfirmedTitle` | Installation status unconfirmed | 安装状态尚未确认 |
| `installBackgroundDone` | Installation finished. View installation details. | 插件安装已完成，可查看安装结果。 |
| `installBackgroundFailed` | Installation failed. View installation details. | 插件安装失败，可查看安装详情。 |
| `installBackgroundUnconfirmed` | Installation status is unconfirmed. View the installation for details. | 安装状态暂未确认，请查看安装任务了解详情。 |
| `installBackgroundApplying` | Installation is being applied and cannot be cancelled. View installation progress. | 安装已进入收尾阶段，无法取消，可查看安装进度。 |
| `installStarting` | Preparing installation… | 正在准备安装… |
| `installCancelling` | Stopping installation… | 正在停止安装… |
| `installApplying` | Applying configuration, please wait… | 正在应用配置，请稍候… |
| `installCancelledShort` | Cancelled | 已取消 |
| `installCancelled` | Installation cancelled; the plugin is not enabled, and downloaded files may remain | 已取消安装，插件未启用，下载的文件可能保留 |
| `installCancelUnconfirmed` | Installation has not been confirmed stopped. Retry cancellation or wait for the installation result. {reason} | 尚未确认安装已停止，请重试取消或等待安装结果。{reason} |
| `installEnableNow` | Enable now | 立即启用 |
| `installDetailsShow` | Show install details | 查看安装详情 |
| `installDetailsHide` | Hide install details | 收起安装详情 |
| `installDetailsNoOutput` | No terminal output from this install reached the details | 本次安装详情没有收到终端输出 |
| `installVersion` | Version {version} | 版本 {version} |
| `installSubjectPath` | Local directory | 本地目录 |
| `installSubjectGit` | Git repository | Git 仓库 |
| `installSubjectTarball` | Tarball | 压缩包 |
| `installLocation` | Installs into {dir} | 安装位置：{dir} |
| `installLogPath` | Full log: {path} | 完整日志：{path} |
| `installRetry` | Retry | 重试 |
| `installChangeRegistry` | Change registry | 更换安装源 |
| `installAttempt` | {previous} could not serve the package; retrying through {registry} (registry {index} of {total}) | {previous} 不可用，正在改用 {registry} 重试（第 {index} 个源，共 {total} 个） |
| `installAttemptBadge` | Attempt {index} · {registry} | 第 {index} 次 · {registry} |
| `installFailureNetwork` | The network connection failed | 网络连接失败 |
| `installFailureNetworkAll` | No registry could be reached (tried: {registries}). Check the network or proxy settings, or change the registry and retry. | 所有安装源都无法连接（已尝试：{registries}）。请检查网络或代理设置，或更换安装源后重试。 |
| `installFailureNetworkHost` | {host} could not be reached. A GitHub address or a .tgz link is not fetched through the registry: this machine must reach it directly or through a proxy. If the plugin is also published to npm, enter its package name instead. | 无法连接 {host}。GitHub 地址和 .tgz 直链不经过安装源，需要本机能直接访问它或配置代理；如果这个插件也发布到了 npm，请改填包名。 |
| `installFailureNotFound` | No such plugin was found | 未找到相关插件 |
| `installFailureNoMatchingVersion` | No version matches the request | 没有匹配的版本 |
| `installFailureDiskFull` | The disk is full; the install stopped | 磁盘空间不足，安装已停止 |
| `installFailurePermission` | No write permission; the plugin cannot be installed | 没有写入权限，无法安装 |
| `installFailureBuildBlocked` | A dependency's install scripts need your permission before the install can continue | 有依赖的安装脚本需要你允许后才能继续 |
| `installFailureBuildBlockedManual` | pnpm blocked install scripts; allow them under allowBuilds in pnpm-workspace.yaml and retry | 有依赖的安装脚本被 pnpm 拦下，请在 profile 的 pnpm-workspace.yaml 的 allowBuilds 中放行后重试 |
| `installFailureIntegrity` | The downloaded package failed its integrity check | 下载的安装包校验失败 |
| `installFailureTimeout` | The install timed out | 安装超时 |
| `installFailurePnpmMissing` | pnpm was not found, so nothing can be installed | 没有找到 pnpm，无法安装 |
| `installFailureGeneric` | The install command failed; the details say why | 安装命令失败，原因见安装详情 |
| `installFailedEnabling` | The install finished; enabling the plugin is what failed | 安装已完成，失败发生在启用插件时 |
| `terminalCommandLine` | Command line {n} | 命令第 {n} 行 |
| `terminalRunning` | Running | 运行中 |
| `terminalFailed` | Failed | 失败 |
| `terminalDone` | Done | 已完成 |
| `terminalCopy` | Copy | 复制 |
| `terminalCopied` | Copied | 复制成功 |
| `terminalNoOutput` | No output | 无输出 |
| `terminalCollapseAria` | Collapse output | 收起输出 |
| `terminalCollapse` | Collapse | 收起 |
| `terminalExpandAria` | Expand the remaining {n} output lines | 展开其余 {n} 行输出 |
| `terminalExpand` | … {n} more lines | … 其余 {n} 行 |
| `terminalExitCode` | exit code {code} | 退出码 {code} |
| `terminalSignal` | signal {signal} | 信号 {signal} |
| `terminalNoExitCode` | no exit code | 未正常退出 |
| `installDoneNothing` | Install finished with no new dependency. | 安装完成，没有新增依赖。 |
| `installDoneRestart` | Installed; restart DSH to load it. {reason} | 已安装，请重启 DSH 加载它。{reason} |
| `installDoneApproved` | Install scripts allowed for {names} | 已允许运行安装脚本：{names} |
| `installDoneOtherVersion` | Under pnpm's supply-chain security policy (minimumReleaseAge), versions published more recently than the required age are not installed automatically, so this installation used {installed} instead of the latest version {version}. A newly published version has not completed this waiting period and may contain undetected malicious code or defects. If you need {version}, uninstall the current version and then install {exact} to request that version. | 根据 pnpm 供应链安全策略（minimumReleaseAge），发布时间未满规定时长的版本不会被自动安装，因此本次安装的是 {installed}，而非最新版本 {version}。新发布的版本尚未经过该观察期，可能存在未被发现的恶意代码或缺陷。如确需使用 {version}，请先卸载当前版本，再安装 {exact} 以指定该版本。 |
| `installApprovalTitle` | Install scripts need permission | 需要允许安装脚本 |
| `installApprovalDescription` | These packages have install scripts that pnpm did not run. | 以下包声明了安装脚本，pnpm 默认不运行。 |
| `installApprovalConsequence` | Once allowed, the scripts run here with your permissions, and the permission is saved in this profile. | 允许后，脚本会以你的权限在本机运行，授权保存在当前 profile，之后不再询问。 |
| `installApprovalCaution` | Allow only packages you trust. | 只在信任这些包时允许。 |
| `installApproveAndRetry` | Allow these scripts and retry | 允许这些脚本并重试 |
| `installClose` | Done | 完成 |
| `close` | Close | 关闭 |
| `cancel` | Cancel | 取消 |
| `confirmUninstallTitle` | Uninstall "{name}"? | 卸载「{name}」？ |
| `confirmUninstallDescription` | What it provides goes away once it is uninstalled. | 卸载后它提供的功能会消失。 |
| `confirmUninstall` | Uninstall | 卸载 |
| `failedEnable` | Could not enable: {reason} | 启用失败：{reason} |
| `failedDisable` | Could not disable: {reason} | 停用失败：{reason} |
| `failedUninstall` | Could not uninstall: {reason} | 卸载失败：{reason} |
| `failedRowEnable` | Could not enable the component: {reason} | 组件启用失败：{reason} |
| `failedRowDisable` | Could not disable the component: {reason} | 组件停用失败：{reason} |
| `reasonManagementRequired` | Plugin management needs it; it cannot be switched off or uninstalled. | 插件管理所需，不能停用或卸载 |
| `reasonUnaddressable` | The profile patch cannot address this one uniquely. | 当前 profile 的 patch 无法唯一定位这一项 |
| `reasonUnknownPlugin` | No such plugin. | 找不到该插件 |
| `reasonInvalidSpec` | Enter a valid package name or address. | 请输入有效的包名或地址 |
| `reasonAlreadyInstalled` | This package is already installed; uninstall it before installing another version. | 这个包已经安装；要安装其他版本，请先卸载它 |
| `reasonAmbiguousInstall` | Which package was installed cannot be told from the dependency change. | 无法从依赖变更中确定安装了哪一个包 |
| `reasonNotBundle` | This package declares no bundle, so it cannot be managed as a plugin. | 这个包没有声明组合包，不能作为插件管理 |
| `reasonNotRemovable` | This package is not owned by the profile, or plugin management needs it. | 这个包不属于当前 profile，或者是插件管理所需的组件 |
| `reasonStopProfile` | This profile runs without HMR; stop it and uninstall the package with dsh plugin. | 这个 profile 没有启用 HMR，正在使用的包要停止后用 dsh plugin 卸载 |
| `reasonBundleInUse` | Other configuration still uses this bundle's components; switch them off first. | 其他配置仍在使用这个组合包的组件，请先停用它们 |
| `reasonStaleApproval` | The pending script approvals changed; install again to refresh them. | 待允许的安装脚本列表已变化，请重新安装以刷新 |
| `reasonIncompatibleVersion` | {plugin} is incompatible with DSH {runtime} (requires {requirements}); running it may cause crashes or data loss. | {plugin} 与 DSH {runtime} 不兼容（要求 {requirements}），运行它可能导致崩溃或数据丢失。 |
| `reasonIncompatibleVersionUnnamed` | This plugin is incompatible with the running DSH version; running it may cause crashes or data loss. | 这个插件与当前 DSH 版本不兼容，运行它可能导致崩溃或数据丢失。 |
| `reasonUnsupportedPlatform` | This plugin does not support the operating system running DSH. | 此插件不支持运行 DSH 的主机操作系统 |
| `reasonIncompatibleInstall` | Install a plugin version compatible with this DSH. | 请安装与当前 DSH 兼容的插件版本。 |
| `reasonIncompatibleInstalled` | Uninstall it and install a version compatible with this DSH. | 请卸载后重新安装与当前 DSH 兼容的版本。 |
| `reasonUnexpectedPackage` | The plugin source installed another package or version than requested; the installation was undone. Report it to the plugin's publisher or the index maintainer. | 插件来源安装了与所请求不同的包或版本，已撤销这次安装。请向插件发布者或插件索引维护者报告此问题。 |
| `reasonOperationError` | The Host reported an error. | Host 报告了一个错误 |
| `detailTitle` | Details | 详细介绍 |
| `detailLoading` | Reading details | 正在读取详细介绍 |
| `detailTooLarge` | The details exceed the size limit and were not loaded. | 详细介绍超过大小限制，未加载 |
| `detailNetwork` | Could not reach the source of the details. | 无法连接到详细介绍的来源 |
| `detailInvalid` | The plugin declares an invalid details file. | 插件声明的详细介绍文件无效 |
| `detailFailed` | Could not read the details. | 无法读取详细介绍 |
| `detailFootnotes` | Footnotes | 脚注 |

## ui-plugin-market (`packages/client/ui-plugin-market/src/client/locales.ts`, 95 keys)

| Key | en | zh |
|---|---|---|
| `title` | Discover | 发现 |
| `refresh` | Refresh | 刷新 |
| `loading` | Reading the index | 正在读取索引 |
| `retry` | Retry | 重试 |
| `close` | Close | 关闭 |
| `cancel` | Cancel | 取消 |
| `emptyTitle` | No plugin indexes yet | 还没有插件索引 |
| `emptyDescription` | Add a plugin index to browse and install its plugins here. | 添加一个插件索引，即可在这里浏览和安装其中的插件 |
| `addFirstSource` | Add index source | 添加索引源 |
| `sourcesFailed` | Could not read the index sources. | 无法读取索引源 |
| `manageSources` | Manage index sources… | 管理索引源… |
| `marketMenu` | Switch plugin index, currently {market} | 切换插件索引，当前为 {market} |
| `sourcesTitle` | Index sources | 索引源 |
| `sourcesDescription` | Add a plugin index from a JSON address or a Git repository. | 可以从 JSON 地址或 Git 仓库添加插件索引 |
| `sourcesLabel` | Added index sources | 已添加的索引源 |
| `sourceUrl` | Source address | 源地址 |
| `sourcePath` | Index file path | 索引文件路径 |
| `sourceRef` | Git ref | Git 引用 |
| `sourceDefaultRef` | Default branch | 默认分支 |
| `sourceInvalidGit` | Use an HTTPS or SSH repository address and a valid index path and Git ref. | 请使用 HTTPS 或 SSH 仓库地址，并填写有效的索引路径和 Git 引用 |
| `sourceRepositoryPlaceholder` | https://github.com/owner/repository | https://github.com/owner/repository |
| `sourcePathPlaceholder` | index.json | index.json |
| `sourcePlaceholder` | https://example.com/index.json | https://example.com/index.json |
| `addSource` | Add | 添加 |
| `removeSource` | Remove | 移除 |
| `removeSourceNamed` | Remove {url} | 移除 {url} |
| `sourcesTrust` | Indexes come from third parties. Add only sources you trust: their plugins run with your permissions once installed. | 索引由第三方提供。只添加你信任的来源：其中的插件安装后以你的权限运行 |
| `sourceInvalid` | Use an http or https address without a user name, password, or # fragment. | 请使用 http 或 https 地址，且不要包含用户名、密码或 # 片段 |
| `sourceDuplicate` | This index source is already added. | 已添加过这个索引源 |
| `sourceUnavailable` | Index sources cannot be saved here. | 当前环境无法保存索引源 |
| `sourceFailed` | Could not save the index sources. | 无法保存索引源 |
| `readFailed` | Could not read this index. | 无法读取此索引 |
| `readInvalid` | This index is not in a valid format. | 此索引的格式无效 |
| `readChanged` | This index changed while loading. | 此索引在加载过程中发生了变化 |
| `search` | Search plugins | 搜索插件 |
| `filter` | Labels | 标签 |
| `filterCount` | Labels · {count} | 标签 · {count} |
| `sortBy` | Sort: {sort} | 排序：{sort} |
| `sortRelevance` | Best match | 最佳匹配 |
| `sortDefault` | Default order | 默认顺序 |
| `sortPublished` | Publish date | 发布时间 |
| `switchToAscending` | Sort ascending | 改为升序 |
| `switchToDescending` | Sort descending | 改为降序 |
| `categoriesLabel` | Categories | 分类 |
| `allCategories` | All | 全部 |
| `emptyIndex` | This index lists no plugins. | 此索引没有插件 |
| `noMatches` | No plugins match. | 没有符合条件的插件 |
| `showMore` | Show more | 显示更多 |
| `entryMeta` | {version} · {date} | {version} · {date} |
| `entryMetaAuthor` | {version} · {author} · {date} | {version} · {author} · {date} |
| `openEntry` | View {name} | 查看 {name} |
| `install` | Install | 安装 |
| `installTitle` | Install {name} | 安装 {name} |
| `installVersionTitle` | Install {name} {version} | 安装 {name} {version} |
| `update` | Update | 更新 |
| `updateTitle` | Update {name} to {version} | 将 {name} 更新到 {version} |
| `openInstalled` | View {name} in Installed | 在已安装中查看 {name} |
| `statusInstalled` | Installed | 已安装 |
| `statusUpdate` | Update available | 有新版本 |
| `statusProvided` | Provided by DSH | 随 DSH 提供 |
| `incompatible` | This version is not compatible with the running DSH {runtime}; it requires DSH {range}. | 此版本与当前的 DSH {runtime} 不兼容，它要求 DSH {range} |
| `noCompatibleVersion` | No version is compatible with DSH {runtime} | 没有与当前 DSH {runtime} 兼容的版本 |
| `exempted` | This version is not compatible with the running DSH, but you set a compatibility exemption for it. | 此版本与当前 DSH 不兼容，但你已为它设置了兼容性豁免 |
| `backToList` | Discover | 发现 |
| `factSource` | Source | 来源 |
| `factPackage` | Package | 软件包 |
| `factRegistry` | Registry | 注册表 |
| `factRepository` | Repository | 仓库 |
| `factCommit` | Commit | 提交 |
| `factDirectory` | Directory | 目录 |
| `factPublished` | Published | 发布时间 |
| `factAuthor` | Author | 作者 |
| `factHomepage` | Homepage | 主页 |
| `factSourceCode` | Source code | 源代码 |
| `factCategory` | Category | 分类 |
| `factLabels` | Labels | 标签 |
| `factMarket` | Plugin index | 插件索引 |
| `versionsTitle` | Versions | 版本 |
| `versionsLabel` | Versions of {name} | {name} 的版本 |
| `versionDefault` | Recommended | 推荐 |
| `versionInstalled` | Installed | 当前已安装 |
| `versionIncompatible` | Incompatible | 不兼容 |
| `versionExempted` | Exempted | 已豁免 |
| `versionPrerelease` | Prerelease | 预发布 |
| `confirmTitle` | Install "{name}"? | 安装「{name}」？ |
| `installTrust` | Plugins run on this machine with your permissions. Make sure you trust where this one comes from. | 插件在本机以你的权限运行。请确认你信任它的来源 |
| `detailTitle` | Details | 详细介绍 |
| `detailLoading` | Reading details | 正在读取详细介绍 |
| `detailTooLarge` | The details or their repository exceed the size limit and were not loaded. | 详细介绍或它所在的仓库超过大小限制，未加载 |
| `detailNetwork` | Could not reach the source of the details. | 无法连接到详细介绍的来源 |
| `detailDenied` | Could not access the repository of the details. Check your Git credentials. | 无法访问详细介绍所在的仓库，请检查 Git 凭据 |
| `detailGitUnavailable` | The details are in a repository that must be read with Git, and Git could not run. Install Git, then retry. | 详细介绍所在的仓库需要用 Git 读取，但无法运行 Git。请安装 Git 后重试 |
| `detailInvalid` | The plugin declares an invalid details file. | 插件声明的详细介绍文件无效 |
| `detailFailed` | Could not read the details. | 无法读取详细介绍 |
| `footnotes` | Footnotes | 脚注 |

## ui-plugin-recommendations (`packages/client/ui-plugin-recommendations/src/client/locales.ts`, 24 keys)

| Key | en | zh |
|---|---|---|
| `heading` | Recommended plugin | 推荐插件 |
| `official` | Official | 官方 |
| `detailsFor` | View details: {title} | 查看详情：{title} |
| `version-error` | This plugin is incompatible with this DSH version. Update DSH and retry. | 插件与当前 DSH 版本不兼容，请更新 DSH 后重试。 |
| `management-error` | Could not enable the plugin. Open its details to check the error and retry. | 无法启用插件，请打开详情检查错误后重试。 |
| `enable` | Enable | 启用 |
| `dismiss` | Not now | 暂不需要 |
| `working` | Working… | 正在处理… |
| `scope` | Available in all conversations when enabled | 启用后可在所有会话中使用 |
| `enabled` | Enabled | 已启用 |
| `already-enabled` | Already selected in Plugins. Open details to check its runtime status. | 已在插件页开启，可查看详情了解运行状态 |
| `dismissed` | Dismissed | 已忽略 |
| `restart-required` | Saved. Restart DSH to apply. | 已保存，重启 DSH 后生效 |
| `failed` | Could not enable. Retry or check Plugins. | 启用失败。可重试或在插件页检查。 |
| `retry` | Retry enabling | 重试启用 |
| `unconfirmed` | Could not confirm whether the plugin was enabled. Retry to check. | 无法确认插件是否已启用，可重试确认。 |
| `lookup-failed` | Could not load this plugin’s details. Try again. | 无法读取插件信息，请重试。 |
| `retryLookup` | Try again | 重试 |
| `unavailable` | This plugin cannot be enabled now. Check Plugins. | 这个插件当前无法启用，请在插件页检查。 |
| `unknown` | This recommendation is unavailable. Reopen the conversation. | 找不到这条推荐，请重新打开会话。 |
| `access-denied` | You do not have permission to change this profile. | 没有修改此配置的权限。 |
| `not-live-root` | Use this recommendation in its original conversation. | 请在原会话中操作这条推荐。 |
| `closing` | The service is reloading. Try again shortly. | 服务正在重载，请稍后重试。 |
| `transport` | Could not confirm the result. Refresh and try again. | 无法确认操作结果，请刷新后重试。 |

## ui-reference (`packages/client/ui-reference/src/client/locales.ts`, 17 keys)

| Key | en | zh |
|---|---|---|
| `menu.addToChat` | Add to chat | 添加到对话 |
| `menu.addToChatFailed` | Couldn’t add file. Return to the chat and try again. | 无法添加文件，请返回对话后重试 |
| `section.files` | Files & folders | 文件与文件夹 |
| `section.subagents` | Subagents | 子智能体 |
| `section.sessions` | Sessions | 对话 |
| `candidate.noCwd` | (no cwd) | （无工作目录） |
| `crumb.root` | Workspace | 工作区 |
| `fileOpen.title` | Couldn’t open file | 无法打开文件 |
| `fileOpen.failed` | Couldn’t open “{path}”. Try again or close this message. | 无法打开“{path}”，请重试或关闭此提示 |
| `fileOpen.close` | Close | 关闭 |
| `fileOpen.retry` | Retry | 重试 |
| `time.now` | now | 刚刚 |
| `time.minutes` | {n}min | {n}分钟 |
| `time.hours` | {n}h | {n}小时 |
| `time.days` | {n}d | {n}天 |
| `time.months` | {n}mo | {n}个月 |
| `time.years` | {n}y | {n}年 |

## ui-schedule (`packages/client/ui-schedule/src/client/locales.ts`, 76 keys)

| Key | en | zh |
|---|---|---|
| `trigger.label` | Automation tasks | 自动化任务 |
| `list.loading` | Loading automation tasks… | 正在加载自动化任务… |
| `list.error` | Could not load automation tasks. | 无法加载自动化任务。 |
| `list.retry` | Retry | 重试 |
| `delete.action` | Delete | 删除 |
| `delete.pending` | Deleting… | 正在删除… |
| `delete.label` | Delete automation task: {title} | 删除自动化任务：{title} |
| `list.open` | Open automation task details: {title} | 打开自动化任务详情：{title} |
| `trigger.one` | {count} automation task | {count} 个自动化任务 |
| `trigger.other` | {count} automation tasks | {count} 个自动化任务 |
| `list.aria` | Enabled automation tasks | 已开启的自动化任务 |
| `list.nextRun` | Next run | 下次运行 |
| `frequency.once` | Once | 单次 |
| `frequency.every` | Every {value} {unit} | {value}{unit}一次 |
| `frequency.hostMonthly` | Monthly on day {days} at {time}, or month end | 每月 {days} 日 {time}，不足该日则月末 |
| `frequency.hostDailyInterval` | Every {interval} days at {time} | 每 {interval} 天 {time} |
| `frequency.hostWeeklyInterval` | Every {interval} weeks on {weekdays} at {time} | 每 {interval} 周的周{weekdays} {time} |
| `frequency.hostMonthlyInterval` | Every {interval} months on day {days} at {time}, or month end | 每 {interval} 个月的 {days} 日 {time}，不足该日则月末 |
| `frequency.hostZone` | {rule} ({timeZone}) | {rule}（{timeZone}） |
| `frequency.hostCustom` | Custom | 自定义 |
| `time.locale` | en | zh-CN |
| `time.utcPrefix` | UTC | UTC |
| `frequency.daily` | Daily at {time} ({timeZone}) | 每天 {time}（{timeZone}） |
| `frequency.dailyLocal` | Daily at {time} | 每天 {time} |
| `frequency.weekly` | Weekly on {weekdays} at {time} ({timeZone}) | 每周{weekdays} {time}（{timeZone}） |
| `frequency.weeklyLocal` | Weekly on {weekdays} at {time} | 每周{weekdays} {time} |
| `frequency.cron` | Custom ({timeZone}) | 自定义（{timeZone}） |
| `frequency.cronLocal` | Custom | 自定义 |
| `frequency.cronRule` | {rule} ({timeZone}) | {rule}（{timeZone}） |
| `cron.list.join` | ,  | 、 |
| `cron.part.join` |   |   |
| `cron.weekday.name` | {weekday} | 周{weekday} |
| `cron.weekday.range` | {from}–{to} | {from}至{to} |
| `cron.months` |  in {months} | （{months}） |
| `cron.day.every` | Every day{months} | 每天{months} |
| `cron.day.weekdays` | {weekdays}{months} | {weekdays}{months} |
| `cron.day.monthDays` | Day {days} of every month{months} | 每月 {days} 日{months} |
| `cron.day.both` | Day {days} of every month or {weekdays}{months} | 每月 {days} 日或{weekdays}{months} |
| `cron.day.bothStarred` | Day {days} of every month and {weekdays}{months} | 每月 {days} 日且{weekdays}{months} |
| `cron.hours.range` | {from}–{to} | {from} 至 {to} |
| `cron.hours.list` | {hours} | {hours} |
| `cron.time.everyMinute` | Every minute | 每分钟 |
| `cron.time.everyMinutes` | Every {step} minutes | 每 {step} 分钟 |
| `cron.time.joinedEveryMinute` | every minute | 每分钟 |
| `cron.time.joinedEveryMinutes` | every {step} minutes | 每 {step} 分钟 |
| `cron.time.everyHour` | Every hour | 每小时 |
| `cron.time.joinedEveryHour` | every hour | 每小时 |
| `cron.time.everyNHours` | Every {count} hours | 每 {count} 小时 |
| `cron.time.joinedEveryNHours` | every {count} hours | 每 {count} 小时 |
| `cron.time.hourlyAt` | Every hour at minute {minutes} | 每小时的第 {minutes} 分钟 |
| `cron.time.joinedHourlyAt` | every hour at minute {minutes} | 每小时的第 {minutes} 分钟 |
| `cron.time.hoursEveryMinute` | every minute during hours {hours} | {hours} 点的每分钟 |
| `cron.time.hoursEveryMinutes` | every {step} minutes during hours {hours} | {hours} 点内每 {step} 分钟 |
| `cron.time.at` | at {times} | {times} |
| `cron.time.hoursAt` | at minute {minutes} of hours {hours} | {hours} 点的第 {minutes} 分钟 |
| `frequency.weekday.join` | ,  | 、 |
| `frequency.weekday.1` | Mon | 一 |
| `frequency.weekday.2` | Tue | 二 |
| `frequency.weekday.3` | Wed | 三 |
| `frequency.weekday.4` | Thu | 四 |
| `frequency.weekday.5` | Fri | 五 |
| `frequency.weekday.6` | Sat | 六 |
| `frequency.weekday.7` | Sun | 日 |
| `unit.day.one` | day | 天 |
| `unit.day.other` | days | 天 |
| `unit.hour.one` | hour | 小时 |
| `unit.hour.other` | hours | 小时 |
| `unit.minute.one` | minute | 分钟 |
| `unit.minute.other` | minutes | 分钟 |
| `unit.second.one` | second | 秒 |
| `unit.second.other` | seconds | 秒 |
| `relative.now` | Due now | 现在到期 |
| `relative.future` | in {value} {unit} | {value}{unit}后 |
| `relative.overdue` | {value} {unit} overdue | 已逾期 {value}{unit} |
| `mark.aria` | {count} automation tasks | {count} 个自动化任务 |
| `hover.more` | {count} more | 另有 {count} 个任务 |

## ui-secret-mask (`packages/client/ui-secret-mask/src/client/locales.ts`, 2 keys)

| Key | en | zh |
|---|---|---|
| `secret.reveal` | Show secret | 显示密钥 |
| `secret.hide` | Hide secret | 隐藏密钥 |

## ui-session-panel (`packages/client/ui-session-panel/src/client/locales.ts`, 7 keys)

| Key | en | zh |
|---|---|---|
| `panel.name` | Session panel | 会话面板 |
| `toggle.show` | Show session panel | 显示会话面板 |
| `toggle.hide` | Hide session panel | 隐藏会话面板 |
| `toggle.unavailable` | Switch to the Chat view to show the session panel | 切换到「对话」视图后可显示会话面板 |
| `section.environment` | Environment | 环境 |
| `project.label` | Working folder | 工作目录 |
| `project.actions` | Working folder actions | 工作目录操作 |

## ui-settings-account (`packages/client/ui-settings-account/src/client/locales.ts`, 93 keys)

| Key | en | zh |
|---|---|---|
| `modelSignInRequired` | Model unavailable. Please sign in and try again. | 当前模型暂不可用，请登录后再试 |
| `sessionExpired` | You have signed out of your account, please log in again. | 登录信息已失效，请重新登录 |
| `onboardingArtworkLocale` | en | zh |
| `onboardingWelcome` | Welcome to | 欢迎使用 |
| `onboardingBrand` | DeepSeek Harness | DeepSeek Harness |
| `onboardingIntroduction` | DeepSeek Harness works in a local folder and uses tools to read and write files on your computer. It can help you research and organize information, create documents and spreadsheets, write code, troubleshoot issues, and more. | DeepSeek Harness 会以本地文件夹作为工作区，通过调用各种工具，读写本机文件，完成搜索整理资料、制作文档表格、编写代码、排查问题等各种任务。 |
| `onboardingStart` | Get started | 开始设置 |
| `onboardingCredit` | Add credits | 准备可用额度 |
| `onboardingCreditDescription` | DeepSeek Harness charges credits based on the tokens used by models and tools. Add credits in advance to keep your tasks running without interruption. Your balance is only used while the agent is working on a task. | DeepSeek Harness 执行任务时，会根据模型与工具使用的 token 量扣除额度。请提前添加额度，避免任务在执行过程中被迫中断。你的余额只会在 Agent 实际执行任务时消耗。 |
| `onboardingTopUp` | Add credits | 去充值 |
| `onboardingLater` | Next | 下一步 |
| `onboardingFundedTopUp` | Add credits | 去充值 |
| `onboardingPurposePrefix` | What would you like | 你希望 |
| `onboardingPurposeSuffix` | to help with? | 帮你做什么？ |
| `onboardingPurposeDescription` | We’ll tailor the interface and tools to fit the way you work. | 我们会根据你的选择调整界面和工具，以更适合你的工作方式。 |
| `onboardingOffice` | Office & creative work | 办公与创作 |
| `onboardingOfficeDescription` | Edit documents, organize data, create presentations, and more | 编辑文档、整理数据和制作演示文稿等 |
| `onboardingDevelopment` | Coding & development | 代码与开发 |
| `onboardingDevelopmentDescription` | Edit code, debug issues, run commands, manage project files, and more | 修改代码、调试问题、运行命令和管理项目文件等 |
| `onboardingContinue` | Continue | 继续 |
| `onboardingProcess` | How much detail would you like to see? | 你希望看到多少工作过程？ |
| `onboardingProcessDescription` | This only changes how progress is shown, not what DeepSeek Harness can do. | 这只会影响工作过程的展示方式，不会影响 DeepSeek Harness 的工作能力。 |
| `onboardingCompact` | Results only | 聚焦结果 |
| `onboardingCompactDescription` | See just the results in a clean, simple interface | 只看结果，保持界面简洁明了 |
| `onboardingStandard` | Key details | 关键细节 |
| `onboardingStandardDescription` | Focus on results, with only the most important steps and actions shown | 结果优先，仅展示重要步骤和关键操作 |
| `onboardingDetailed` | Full details | 完整过程 |
| `onboardingDetailedDescription` | See the full process for easier debugging and troubleshooting | 查看完整工作过程，方便调试和排查问题 |
| `onboardingEnter` | Open app | 进入应用 |
| `onboardingBack` | Back | 上一步 |
| `onboardingSkip` | Skip | 跳过 |
| `onboardingSkipTitle` | Skip setup? | 跳过设置？ |
| `onboardingSkipDescription` | You can change how progress, performance, and usage are displayed, or enable Coding Tools, anytime in Settings → General. | 你可以随时前往 设置 → 通用设置 中调整工作过程、性能与用量展示方式或开启代码工作工具。 |
| `onboardingKeepSetting` | Continue setup | 继续设置 |
| `onboardingNoCreditTitle` | Skip adding credits? | 暂时跳过充值？ |
| `onboardingNoCreditDescription` | DeepSeek Harness can’t start new tasks without credits. You can add them later in Settings → Account. | 没有可用额度时，DeepSeek Harness 将无法开始新的任务。你可以稍后前往 设置 → 账号与余额 进行充值。 |
| `onboardingUnderstood` | Got it | 我知道了 |
| `onboardingGoTopUp` | Add credits | 前往充值 |
| `onboardingSaveFailed` | Could not save settings. Try again. | 未能保存设置，请重试。 |
| `onboardingRetry` | Retry | 重试 |
| `onboardingLoading` | Loading settings… | 正在加载设置… |
| `close` | Close | 关闭 |
| `addApiKey` | Add API Key | 添加 API Key |
| `retry` | Sign in again | 重新登录 |
| `loginTitle` | Get started | 开始使用 |
| `loginDescription` | Sign in to your DeepSeek account or add an API Key to get started. Your projects and files are stored locally. | 登录 DeepSeek 账号，或添加 API Key，即可开始使用。你的项目和文件保存在本地。 |
| `browserTitle` | Waiting for sign in | 等待登录 |
| `browserPrompt` | Page did not open automatically?  | 没有自动打开新页面？ |
| `copyLink` | Copy sign-in link | 复制登录链接 |
| `copiedLink` | Link copied | 链接已复制 |
| `copyFailed` | Copy failed | 复制失败 |
| `browserDescription` | , then open it in your browser to finish signing in. | ，手动打开登录页完成登录。 |
| `timeoutTitle` | Sign in timed out | 登录已超时 |
| `timeoutDescription` | Sign in again to continue. | 请重新登录后继续操作。 |
| `failureTitle` | Could not sign in | 登录失败 |
| `platformFailed` | Could not complete the operation. Try again. | 操作未完成，请重试 |
| `platformRetry` | Retry | 重试 |
| `loading` | Loading… | 加载中… |
| `backToHarness` | Back to DeepSeek Harness | 返回 DeepSeek Harness |
| `settings` | Settings | 设置 |
| `contactUs` | Feedback | 意见反馈 |
| `menu` | Account menu | 账号菜单 |
| `nav` | Account | 账号与余额 |
| `signedIn` | Signed in to DeepSeek | 已登录 DeepSeek |
| `signedOut` | Not signed in | 尚未登录 |
| `signIn` | Sign in | 登录 |
| `signOut` | Sign out | 退出登录 |
| `signOutUnknownDescription` | Could not check running tasks. Signing out may interrupt tasks using this account. Sign out now? | 暂时无法确认任务状态。退出登录可能会中断使用此账号的任务，是否继续？ |
| `signOutDescription` | Signing out will not delete any data. You can sign in to this account again. | 退出登录不会丢失任何数据，你仍可以登录此账号。 |
| `signOutRunningDescription` | Tasks are currently running. Signing out will interrupt them. Sign out now? | 当前有进程正在执行中，点击“退出登录”，将会打断进程，是否即刻退出登录？ |
| `cancel` | Cancel | 取消 |
| `open` | Open browser | 打开浏览器 |
| `initializing` | Starting sign in… | 正在发起登录… |
| `waiting` | Continue in your browser | 请在浏览器中继续 |
| `completing` | Completing sign in… | 正在完成登录… |
| `expired` | Sign in expired. Try again. | 登录已过期，请重试。 |
| `failed` | Could not complete the operation. Try again. | 操作未完成，请重试。 |
| `noResponse` | Something went wrong. Please check your network connection and try again. | 操作未完成，可能是网络异常，请检查你的网络状况后重试 |
| `settingsSignedOutTitle` | You are not signed in to DeepSeek Harness | 当前未登录 DeepSeek Harness 账号 |
| `settingsSignedOutDescription` | Sign in to DeepSeek Harness to get your dedicated API Key | 登录 DeepSeek Harness 账号获取专属 API Key |
| `signInDescription` | Use your DeepSeek account to get started. | 登录 DeepSeek 账号以开始使用 |
| `profileUnavailable` | Account details are not available yet. | 账号资料暂不可用 |
| `balance` | Topped-up balance | 充值余额 |
| `bonusBalance` | Granted balance | 赠金余额 |
| `balanceUnavailable` | View on Platform | 前往开放平台查看 |
| `balanceSignedOut` | Sign in to view | 登录后查看 |
| `accountInfo` | More account information | 更多账号信息 |
| `more` | More | 更多 |
| `usage` | View usage | 查询用量 |
| `topUp` | Top up | 充值 |
| `quotaTitle` | No balance available | 当前无可用余额 |
| `quotaDescription` | DeepSeek Harness cannot start a new task with this account when no balance is available. Would you like to top up? You can also top up later in Settings → Account. | 没有可用额度时，DeepSeek Harness 无法开始新的任务，是否前往充值？或者可以稍后前往 设置 → 账号与余额 进行充值。 |
| `quotaTopUp` | Top up | 去充值 |

## packages/client/ui-settings-account/src/client/locales/onboarding.ts

(no flat `en` export; exports: onboardingDe, onboardingEn, onboardingEs, onboardingFr, onboardingJa, onboardingPt, onboardingRu, onboardingZh)

## ui-settings-agent-loop (`packages/client/ui-settings-agent-loop/src/client/locales.ts`, 12 keys)

| Key | en | zh |
|---|---|---|
| `title` | Agent loop | Agent 循环 |
| `description` | Control how the Agent dispatches tool calls. | 控制 Agent 派发工具调用的方式。 |
| `maxParallel` | Parallel tool calls | 并行工具调用数 |
| `maxParallelHint` | Upper bound on parallel-safe calls running at once within one step. | 同一步内最多同时运行多少个可并行的调用。 |
| `overridden` | Overridden | 已覆盖 |
| `reset` | Reset to default | 恢复默认 |
| `readOnly` | This deployment stores settings read-only. | 本部署的设置为只读。 |
| `unavailable` | This plugin is not loaded, so it cannot be configured right now. | 该插件当前未加载，暂时无法配置。 |
| `save` | Save | 保存 |
| `saving` | Saving… | 保存中… |
| `saveFailed` | The deployment did not accept these values; they were left for you to correct. | 本部署没有接受这些值，已保留供你修改。 |
| `invalidNumber` | Enter a number, or leave blank to use the default. | 请填数字；留空表示使用默认值。 |

## ui-settings-general (`packages/client/ui-settings-general/src/client/locales.ts`, 65 keys)

| Key | en | zh |
|---|---|---|
| `desktop.channel.title` | Update channel | 更新渠道 |
| `desktop.channel.description` | Stable is suitable for everyday use. Development offers early access to new features but may be unstable. | 正式版适合日常使用；开发版可提前体验新功能，但可能不稳定。 |
| `desktop.channel.stable` | Stable | 正式版 |
| `desktop.channel.nightly` | Development | 开发版 |
| `desktop.channel.unavailable` | Configuration unavailable | 配置不可用 |
| `desktop.channel.error` | Could not apply update settings. Open the desktop update indicator for details. | 未能应用更新配置。请点击桌面更新入口查看原因。 |
| `desktop.channel.readError` | Could not read the update channel. Restart the app. | 无法读取更新渠道状态，请重启应用。 |
| `desktop.update.configurationFailed` | Could not apply update settings. Open the desktop update indicator for details. | 未能应用更新配置。请点击桌面更新入口查看原因。 |
| `desktop.channel.result.applied` | Update channel changed | 更新渠道已切换 |
| `desktop.channel.result.configuration` | Settings file error; updates are paused | 配置文件异常，更新已暂停 |
| `desktop.channel.details` | View details | 查看详情 |
| `desktop.channel.result.save` | Could not save | 保存失败 |
| `desktop.channel.result.uncertain` | Settings save error | 设置保存异常 |
| `desktop.channel.result.format` | Could not save: invalid settings file | 保存失败，配置文件格式有误 |
| `desktop.channel.result.permission` | Could not save: permission denied | 保存失败，没有写入权限 |
| `desktop.channel.result.apply` | Settings save error | 设置保存异常 |
| `desktop.update.configuration.read` | Updates paused: cannot read settings file | 更新已暂停：无法读取配置文件 |
| `desktop.update.configuration.format` | Updates paused: invalid settings file | 更新已暂停：配置文件格式有误 |
| `desktop.update.configuration.channel` | Updates paused: channel must be nightly or stable | 更新已暂停：channel 只能是 nightly 或 stable |
| `desktop.update.configuration.cleanup` | Updates paused: cannot discard previous update; restart the app | 更新已暂停：无法清理旧更新，请重启应用 |
| `trigger` | Settings | 设置 |
| `shortcut.open` | Open settings | 打开设置 |
| `desktop.update.available` | Update | 新版本 |
| `desktop.update.checking` | Checking for updates… | 正在检查更新… |
| `desktop.update.progress` | {percent}% | {percent}% |
| `desktop.update.verifying` | Verifying update files… | 正在校验更新文件… |
| `desktop.update.installing` | Preparing to restart… | 正在准备重启… |
| `desktop.update.ready` | Install and Restart | 安装并重启 |
| `desktop.update.retry` | Retry update | 重试更新 |
| `desktop.update.versionDetail` | {label}: {version} | {label}：{version} |
| `desktop.update.downloadDetail` | Downloading update: {percent}%⏎Target version: {version} | 正在下载更新：{percent}%⏎目标版本：{version} |
| `desktop.update.checkFailed` | Could not check for updates. Please try again later. | 检查更新失败，请稍后重试。 |
| `desktop.update.downloadFailed` | Could not download the update. Please try again. | 下载更新失败，请重试。 |
| `desktop.update.downloadSpaceFailed` | Not enough disk space to download the update. Free up space, then retry. | 磁盘空间不足，无法下载更新。请释放空间后重试。 |
| `desktop.update.downloadPermissionFailed` | Cannot write the update files. Check the folder permissions and retry. | 无法写入更新文件，请检查目录权限后重试。 |
| `desktop.update.downloadBusyFailed` | An update file is in use. Close the program using it, then retry. | 更新文件正被占用，请关闭占用它的程序后重试。 |
| `desktop.update.installFailed` | Could not install the update. Please try again later. | 安装更新失败，请稍后重试。 |
| `desktop.update.checkNetworkFailed` | Could not check for updates. Check your connection and try again. | 检查更新失败，请检查网络连接后重试。 |
| `desktop.update.downloadNetworkFailed` | Could not download the update. Check your connection and try again. | 下载更新失败，请检查网络连接后重试。 |
| `desktop.update.installNetworkFailed` | Could not install the update. Check your connection and try again. | 安装更新失败，请检查网络连接后重试。 |
| `desktop.update.fullscreenTimeout` | Could not exit fullscreen. Exit fullscreen, then retry the update. | 无法退出全屏，请退出全屏后重试更新 |
| `desktop.update.stopFailed` | Could not safely stop the tasks. The update has not been installed. Please try again later. | 未能安全停止任务，更新尚未安装，请稍后重试。 |
| `desktop.update.tasksChanged` | New tasks have started. Confirm again to stop the tasks and update. | 有新任务开始运行，请重新确认是否停止任务并更新。 |
| `desktop.update.tasksUnavailable` | Task status is unavailable. Try updating again when the workspace is ready. | 无法确认任务状态，请在工作区就绪后重试更新。 |
| `title` | Settings | 设置 |
| `close` | Close | 关闭 |
| `openDocument` | Open configuration file | 打开配置文件 |
| `openDocument.error` | Could not open configuration file | 无法打开配置文件 |
| `general.nav` | General | 通用设置 |
| `general.currentVersion` | Current version: {version} | 当前版本：{version} |
| `developerTools.title` | Show coding view | 显示代码工作视图 |
| `developerTools.error` | Could not save. Please try again. | 保存失败，请重试 |
| `developerTools.description` | Shows trajectory, code diffs, and all Agent presets | 开启后，显示轨迹、本轮代码差异，可选择完整的 Agent 预设切换 |
| `connection.error` | Disconnected | 连接异常，刷新重试 |
| `connection.connecting` | Reconnecting | 重新连接中 |
| `connection.connected` | Connected | 连接成功 |
| `connection.reconnect` | Disconnected, reconnect now | 连接异常，点击立即重连 |
| `connection.restart` | Reconnecting, reconnect now | 连接中断，正在重试，点击立即重连 |
| `hostRelease.title` | Service version changed | 服务版本变化 |
| `hostRelease.description` | The service version changed. This page paused live updates; reload to load the new version. | 服务版本已变化，本页面已暂停热更新，刷新后加载新版本。 |
| `hostRelease.service` | Service | 服务 |
| `hostRelease.page` | Page | 页面 |
| `hostRelease.unknown` | Unknown | 未解析 |
| `hostRelease.reload` | Reload to load the new version | 刷新以加载新版本 |
| `hostRelease.later` | Not now | 暂不刷新 |

## ui-settings-models (`packages/client/ui-settings-models/src/client/locales.ts`, 173 keys)

| Key | en | zh |
|---|---|---|
| `nav` | Models | 模型 |
| `deepSeekAccount` | DeepSeek Account | DeepSeek 账号 |
| `title` | Models | 模型 |
| `intro` | Enter your API keys to use models from the following providers. | 填入各提供商的 API 密钥即可使用其模型。 |
| `edit` | Edit | 编辑 |
| `editProvider` | Edit {provider} | 编辑 {provider} |
| `remove` | Delete | 删除 |
| `removeProvider` | Delete {provider} | 删除 {provider} |
| `deleteTitle` | Delete {provider}? | 删除 {provider}？ |
| `deleteDescription` | Deleting {provider} removes its configuration. Any credential it uses is managed elsewhere and will be kept. | 删除 {provider} 会移除其配置；其使用的凭证（如有）由其他位置管理，将会保留。 |
| `deleteDescriptionWithCredential` | Deleting {provider} removes its configuration and stored API key. | 删除 {provider} 会移除其配置和存储的 API 密钥。 |
| `deleteConfirm` | Delete {provider} | 删除 {provider} |
| `deleting` | Deleting {provider}… | 正在删除 {provider}… |
| `add` | Add model provider | 添加模型提供商 |
| `addMode` | How to add | 添加方式 |
| `addCatalog` | Third-party model provider | 第三方模型提供商 |
| `addCustom` | Custom model API | 自定义模型 API |
| `addCatalogHint` | Pick OpenAI, Anthropic, Kimi, or another provider from the built-in catalog and enter its API key. | 从内置目录中选择 OpenAI、Anthropic、Kimi 等提供商，填入其 API 密钥即可使用。 |
| `addCustomHint` | Connect a relay, a self-hosted server, or any other OpenAI-, Anthropic-, or Gemini-compatible endpoint by its base URL, protocol, and models. | 连接中转站、自部署服务或其他兼容 OpenAI / Anthropic / Gemini 协议的接口，需填写 API 地址、协议和模型。 |
| `addCatalogExhausted` | Every catalog provider is already configured. | 目录中的提供商都已添加。 |
| `addCustomUnavailable` | No API protocol is available to declare. | 没有可用的 API 协议。 |
| `provider` | Provider | 提供商 |
| `close` | Close | 关闭 |
| `cancel` | Cancel | 取消 |
| `apply` | Apply | 保存 |
| `applying` | Applying… | 保存中… |
| `savedProvider` | Saved {provider}. | 已保存 {provider}。 |
| `credentialConfigured` | API key configured | API 密钥已配置 |
| `credentialMissing` | API key missing | API 密钥缺失 |
| `accountSignedIn` | Signed in | 已登录 |
| `readOnly` | The settings document is read-only in this deployment. | 当前部署的设置文档为只读。 |
| `loadFailed` | Loading the provider directory failed | 加载提供商目录失败 |
| `conflict` | Someone else changed these settings while this card was open. Close it and reopen to edit the current values. | 这张卡片打开期间，这些设置已被其他地方改动。请关闭后重新打开，在当前值上编辑。 |
| `retry` | Retry | 重试 |
| `keyInput` | API key | API 密钥 |
| `keyReveal` | Show secret | 显示密钥 |
| `keyHide` | Hide secret | 隐藏密钥 |
| `keyPlaceholder` | Enter your API key | 输入 API 密钥 |
| `keyPlaceholderFallback` | Leave blank to use env as auth ({hint}) | 留空使用环境认证（{hint}） |
| `keySaved` | Use the existing saved API key. | 使用已保存的 API key。 |
| `keyReplacePending` | Apply to replace the saved API key. | 保存以替换已保存的 API key。 |
| `keyRemovePending` | Apply to clear the saved API key and use environment authentication. | 保存以清除已保存的 API key，并改用环境认证。 |
| `keyRemovePendingEnvironment` | Apply to clear the saved API key. Environment authentication will be used ({hint}). | 保存以清除已保存的 API key。之后使用环境认证（{hint}）。 |
| `keyRemoveApplied` | Key cleared. Apply again to finish settings; this deletion cannot be undone. | 密钥已清除，请重试保存以完成配置更新；此删除无法撤销 |
| `keyFallbackMissing` | Env var not detected. Enter an API key, or configure {hint} in your env. | 未检测到环境变量。请填写 API 密钥，或设置环境变量 {hint}。 |
| `keyFallbackDetected` | Env var detected. ({hint}) | 已检测到环境变量（{hint}） |
| `keyFallbackDetectedHidden` | Env var detected. | 已检测到环境变量 |
| `keyFallbackUnchecked` | Environment credential status has not been confirmed. | 环境凭据状态尚未确认 |
| `keyHelp` | Saved credentials are used first. Environment fallbacks shown here, in order: {env}. Sources are launch environment, $cwd/.env, then $DSH_HOME/.env. | 优先使用已保存的凭据。此处显示的环境后备按以下顺序排列：{env}。来源依次为启动环境、$cwd/.env、$DSH_HOME/.env。 |
| `authHelp` | Authentication details | 认证说明 |
| `customized` | Customized settings | 自定义设置 |
| `baseUrl` | Base URL | API 地址 |
| `baseUrlDefault` | No default endpoint | 没有默认地址 |
| `baseUrlEnvironment` | Provider endpoint configuration: {env} | 提供方地址配置：{env} |
| `baseUrlConfigured` | Provider-configured endpoint | 由提供方配置地址 |
| `baseUrlPlaceholder` | {url} | {url} |
| `deepSeekBaseUrl` | https://api.deepseek.com/anthropic (Default to use DEEPSEEK_BASE_URL) | https://api.deepseek.com/anthropic（默认使用环境 DEEPSEEK_BASE_URL） |
| `deepSeekEndpointHint` | Use an API endpoint compatible with Anthropic Messages. | 请填写兼容 Anthropic Messages 协议的 API 地址。 |
| `retryPolicy` | Retry policy | 重试策略 |
| `retryModeDefault` | Default ({mode}) | 默认（{mode}） |
| `retryModeNormal` | Transient errors | 仅临时错误 |
| `retryModeAlways` | All errors | 所有错误 |
| `retryAlwaysHint` | Failed requests retry until they succeed or the turn is stopped. | 失败的请求会持续重试，直到成功或本轮被停止。 |
| `retryMaxRetries` | Max retries | 最大重试次数 |
| `retryCodes` | Error codes | 错误码 |
| `retryCodeEmptyResponse` | Empty response | 空响应 |
| `retryCodeRateLimit` | Rate limited | 请求限流 |
| `retryCodeServer` | Server error | 服务器错误 |
| `retryCodeTimeout` | Timeout | 超时 |
| `retryCodeTransport` | Network error | 网络错误 |
| `retryCodeStreamClosed` | Stream closed early | 流提前结束 |
| `retryCodeMalformedResponse` | Malformed response | 响应格式错误 |
| `retryCodeQuota` | Quota exceeded | 配额已用尽 |
| `retryCodeCustom` | Custom error code | 自定义错误码 |
| `retryCodeAdd` | Add | 添加 |
| `retryInitialDelay` | Initial delay (ms) | 初始延迟 (ms) |
| `retryMaxDelay` | Max delay (ms) | 最大延迟 (ms) |
| `retryJitter` | Jitter ratio | 抖动比例 |
| `retryBackoff` | Backoff | 退避 |
| `retryValueNumber` | Enter a number. | 请输入数字。 |
| `retryValueInteger` | Enter a whole number. | 请输入整数。 |
| `retryValuePositive` | Must be greater than 0. | 必须大于 0。 |
| `retryValueMin` | Must be at least {min}. | 不能小于 {min}。 |
| `retryValueMax` | Must be at most {max}. | 不能大于 {max}。 |
| `retryCodesInvalid` | Error codes must be non-empty text. | 错误码必须是非空文本。 |
| `retryCodesDuplicate` | Each error code may appear once. | 每个错误码只能出现一次。 |
| `retryDelayOrder` | Initial delay cannot exceed max delay. | 初始延迟不能大于最大延迟。 |
| `models` | Models | 模型目录 |
| `modelsInherited` | Using the adapter defaults | 正在使用适配器默认模型 |
| `modelsCustomized` | Customized model catalog | 已自定义模型目录 |
| `resetModels` | Restore defaults | 恢复默认模型 |
| `model` | Model | 模型 |
| `modelId` | Model ID | 模型 ID |
| `modelName` | Display name | 显示名称 |
| `modelNamePlaceholder` | Uses the model ID when empty | 留空时使用模型 ID |
| `contextWindow` | Context window | 上下文窗口 |
| `contextWindowPlaceholder` | Uses the provider default | 使用提供商默认值 |
| `maxTokens` | Max output tokens | 最大输出 token 数 |
| `maxTokensPlaceholder` | Uses the provider default | 使用提供商默认值 |
| `modelAdvanced` | Model options | 模型选项 |
| `modelInputTypes` | Input types | 输入类型 |
| `modelInputText` | Text | 文本 |
| `modelInputImage` | Image | 图片 |
| `modelReasoning` | Reasoning levels | 推理等级 |
| `modelReasoningLevel` | Level | 档位 |
| `modelReasoningValue` | API value | API 参数值 |
| `modelReasoningHelp` | About reasoning levels | 推理等级说明 |
| `modelReasoningHelpText` | The API value is sent in the request's reasoning-effort field, such as OpenAI's reasoning_effort. It defaults to the level name; where the model provider's API documentation specifies a different value, follow it. Off turns reasoning off and needs no value; a value already written in the configuration is kept and sent. | API 参数值会写入请求的推理强度字段（如 OpenAI 的 reasoning_effort），默认与档位名相同；如有不同，以模型提供商的 API 文档为准。Off 表示关闭思考，不需要填写参数值；配置中已写入的值会保留并发送。 |
| `modelReasoningNeedsLevel` | Add at least one level besides Off, or turn reasoning levels off. | 至少添加一个 Off 以外的档位；不需要思考请关闭推理等级。 |
| `modelReasoningValueRequired` | Every level besides Off needs an API value, and no value can be empty. | Off 以外的档位都需要填写 API 参数值，且参数值不能为空字符串。 |
| `modelReasoningLevelsOnly` | This API protocol accepts only the minimal, low, medium, and high levels, each with its level name as the API value. Change or remove the other levels. | 此 API 协议仅接受 minimal、low、medium 和 high 档位，且每个档位的 API 参数值须与档位名称相同。请修改或删除其他档位。 |
| `modelReasoningAdd` | Add level | 添加档位 |
| `modelReasoningRemove` | Delete level | 删除档位 |
| `modelReasoningOffValuePlaceholder` | Turns reasoning off | 关闭思考 |
| `addModel` | Add model | 添加模型 |
| `removeModel` | Delete model | 删除模型 |
| `reorderModel` | Reorder model | 调整模型顺序 |
| `reorderModelHelp` | Drag to reorder, or use the up and down arrow keys. | 拖动排序，或使用上下方向键调整顺序。 |
| `modelsEmpty` | No models will be shown in the selector. Unlisted IDs can still be sent directly. | 模型选择器中将不显示任何模型；目录外 ID 仍可直接发送。 |
| `keyBlank` | Enter the API key, or leave the field empty to keep the stored one. | 请输入 API 密钥；留空则保持已存储的密钥。 |
| `keyBlankNew` | Enter the API key, or leave the field empty if this provider authenticates another way. | 请输入 API 密钥；若该提供商以其他方式鉴权，可以留空。 |
| `keyIllegalCharacters` | This API key is not in a valid format. Please check it. | 该 API 密钥格式错误，请检查。 |
| `modelIdRequired` | Model ID is required. | 模型 ID 不能为空。 |
| `modelIdDuplicate` | Model ID must be unique. | 模型 ID 不能重复。 |
| `modelNameInvalid` | Display name cannot be empty. | 显示名称不能为空。 |
| `modelContextInvalid` | Context window must be a positive count, like 131072, 256K, or 1M. | 上下文窗口必须是正数，例如 131072、256K 或 1M。 |
| `modelMaxTokensInvalid` | Max output tokens must be a positive count, like 8192, 64K, or 1M. | 最大输出 token 数必须是正数，例如 8192、64K 或 1M。 |
| `advancedHint` | Other fields live in cordis.patch.yml; edit that section directly. | 其余字段在 cordis.patch.yml 中，请直接编辑对应段。 |
| `modelCapacityInvalid` | A capacity must be a number, optionally suffixed K or M. | 容量需为数字，可加 K 或 M 后缀。 |
| `modelDuplicate` | Each model ID may appear once. | 每个模型 ID 只能出现一次。 |
| `fetchModels` | Fetch available models | 获取可用模型 |
| `fetching` | Asking the provider… | 正在询问提供商… |
| `fetchNeedsBaseUrl` | Enter the base URL first, then fetch. | 请先填写 API 地址，再获取。 |
| `fetchEmpty` | The provider listed no models. Add them by hand. | 该提供商没有列出任何模型，请手动添加。 |
| `fetchTitle` | Choose models | 选择模型 |
| `fetchDescription` | These are the models this provider has available. Checked models make up the list. | 以下是模型提供商的可用模型，勾选的模型即为模型列表。 |
| `fetchSearch` | Search models | 搜索模型 |
| `fetchNoMatches` | No matching models. | 没有匹配的模型。 |
| `fetchSelectAll` | Select all | 全选 |
| `fetchDeselectAll` | Deselect all | 取消全选 |
| `fetchAdopt` | Update list | 更新列表 |
| `fetchKeepOne` | Keep at least one model checked. | 请至少保留一个勾选的模型。 |
| `customTag` | Custom | 自定义 |
| `customRoute` | Provider ID | Provider ID |
| `customRouteHint` | Lowercase identifier, starting with a letter, that uniquely names this provider in requests and as its credential name. | 以小写字母开头的标识，在请求中唯一标识该提供商，并用于派生凭据名。 |
| `customRouteInvalid` | Start with a lowercase letter; then lowercase letters, digits, and dashes. | 需以小写字母开头，之后可用小写字母、数字和短横线。 |
| `customRouteTaken` | A provider already uses this ID. | 已有提供商使用了这个 ID。 |
| `customDisplayName` | Display name | 显示名称 |
| `customApi` | API protocol | API 协议 |
| `customApiUnset` | Not selected | 未选择 |
| `protocolOpenAiCompletions` | OpenAI Chat Completions | OpenAI Chat Completions |
| `protocolOpenAiResponses` | OpenAI Responses | OpenAI Responses |
| `protocolAnthropicMessages` | Anthropic Messages | Anthropic Messages |
| `protocolGemini` | Gemini API | Gemini API |
| `customNeedsBaseUrl` | A custom provider needs a base URL. | 自定义模型 API 需要填写 API 地址。 |
| `customBaseUrlInvalid` | Enter a valid HTTP or HTTPS URL. | 请输入有效的 HTTP 或 HTTPS 地址。 |
| `customNeedsModels` | A custom provider needs at least one model. | 自定义模型 API 至少需要一个模型。 |
| `customBaseUrlPlaceholder` | https://gateway.example/v1 | https://gateway.example/v1 |
| `customAnthropicBaseUrlPlaceholder` | https://gateway.example | https://gateway.example |
| `customGeminiBaseUrlPlaceholder` | https://gateway.example/v1beta | https://gateway.example/v1beta |
| `settingsPathUnresolvable` | unresolvable settings path | 无法解析设置路径 |
| `create` | Create provider | 创建提供商 |
| `creating` | Creating… | 创建中… |
| `welcomeTitle` | Preview Notice | 预览版说明 |
| `welcomeBody` | DeepSeek Harness 0.2 is still in preview, and many areas need continued improvement and refinement. We welcome feedback and suggestions from all developers and users. The new desktop app now targets a broad range of users, while developer-related advanced features can be enabled in the settings. DeepSeek Harness’s product features and plugin APIs are expected to continue rapid iteration and evolution, and will gradually stabilize over time.⏎⏎We look forward to exploring the limits of intelligence together with users and developers around the world, building on open-source, reusable, and composable infrastructure. We welcome everyone to bring their ideas to life with DeepSeek Harness and participate in the community to enrich the plugin ecosystem. | DeepSeek Harness 目前的 0.2 版本仍处于预览阶段，还有许多地方需要持续改进和打磨，希望听取广大开发者和用户的反馈建议。现在，新的桌面端面向广泛用户，开发者相关的进阶功能可在配置中开启使用。预计 DeepSeek Harness 的产品功能以及插件 API 都会继续快速迭代、持续演化，并逐渐趋于稳定。⏎⏎我们期待与全球用户和开发者一起，在开源、可复用、可组合的基础设施之上，共同探索智能上限。欢迎大家用 DeepSeek Harness 将想法变成现实，与社区一起丰富插件生态。 |
| `welcomeContinue` | Continue | 继续 |
| `welcomeError` | The acknowledgement could not be saved. Please try again. | 暂时无法保存确认状态，请重试。 |
| `onboardingTitle` | Add an API key to get started | 添加一个 API Key 开始使用 |
| `onboardingDescription` | Configure the official DeepSeek provider to start building. | 配置 DeepSeek 官方模型，即可开始使用。 |
| `onboardingLater` | Configure later | 稍后配置 |
| `onboardingSave` | Save and continue | 保存并继续 |
| `onboardingSaving` | Saving… | 保存中… |
| `keyRequired` | Enter an API key to continue. | 请输入 API 密钥后继续。 |

## ui-settings-session-log (`packages/client/ui-settings-session-log/src/client/locales.ts`, 4 keys)

| Key | en | zh |
|---|---|---|
| `title` | Upload Session Log when using the official model API | 在使用官方模型 API 时上传 Session Log |
| `description` | Help improve DeepSeek models and products. | 帮助改进 DeepSeek 模型与产品 |
| `saved` | Preference saved | 设置已保存 |
| `failed` | Could not save preference | 无法保存设置 |

## ui-settings-shell (`packages/client/ui-settings-shell/src/client/locales.ts`, 14 keys)

| Key | en | zh |
|---|---|---|
| `title` | Shell | 终端 |
| `description` | Limit how long each command may run and how much it may output. | 限制每条命令最多能跑多久、最多输出多少内容。 |
| `timeoutMs` | Command timeout (ms) | 命令超时（毫秒） |
| `timeoutMsHint` | How long one command may run before it is terminated. | 单条命令允许运行多久，超时即终止。 |
| `maxOutputBytes` | Output cap per stream (bytes) | 单流输出上限（字节） |
| `maxOutputBytesHint` | Output beyond this spills to a temporary file rather than being lost. | 超出部分会转存到临时文件，而不是被丢弃。 |
| `overridden` | Overridden | 已覆盖 |
| `reset` | Reset to default | 恢复默认 |
| `readOnly` | This deployment stores settings read-only. | 本部署的设置为只读。 |
| `unavailable` | This plugin is not loaded, so it cannot be configured right now. | 该插件当前未加载，暂时无法配置。 |
| `save` | Save | 保存 |
| `saving` | Saving… | 保存中… |
| `saveFailed` | The deployment did not accept these values; they were left for you to correct. | 本部署没有接受这些值，已保留供你修改。 |
| `invalidNumber` | Enter a number, or leave blank to use the default. | 请填数字；留空表示使用默认值。 |

## ui-settings-subagent (`packages/client/ui-settings-subagent/src/client/locales.ts`, 35 keys)

| Key | en | zh |
|---|---|---|
| `overridden` | Overridden | 已覆盖 |
| `reset` | Reset to default | 恢复默认 |
| `readOnly` | This deployment stores settings read-only. | 本部署的设置为只读。 |
| `unavailable` | This plugin is not loaded, so it cannot be configured right now. | 该插件当前未加载，暂时无法配置。 |
| `save` | Save | 保存 |
| `saving` | Saving… | 保存中… |
| `saveFailed` | The deployment did not accept these values; they were left for you to correct. | 本部署没有接受这些值，已保留供你修改。 |
| `subagentTitle` | Subagent | 子智能体 |
| `subagentDescription` | Set Subagent recursion depth, count, and models. | 设置子智能体的递归层级、数量和模型。 |
| `subagentLimitsTitle` | Limits | 运行限制 |
| `subagentMaxDepth` | Maximum recursion depth | 最大递归深度 |
| `subagentDepthHelpLabel` | About maximum recursion depth | 最大递归深度说明 |
| `subagentDepthHelp` | Limits how many levels of Subagents an Agent can create. | 限制 Agent 创建子智能体的递归层级。 |
| `subagentDepthZero` | Disable Subagents | 禁用子智能体 |
| `subagentDepthOne` | Only the main Agent can create Subagents | 仅允许主 Agent 创建子智能体 |
| `subagentDepthOverride` | If a tool defines its own maximum recursion depth, that setting takes precedence. | 如果某个工具单独设置了最大递归深度，以该工具的设置为准。 |
| `subagentMaxActive` | Subagent parallelism limit | 子智能体并行数量上限 |
| `subagentCapacityHelpLabel` | About the Subagent parallelism limit | 子智能体并行数量上限说明 |
| `subagentCapacityHelp` | Total live Subagents under the same main Agent, across all recursion levels. The main Agent is excluded. New start requests are rejected when the limit is reached. | 同一主 Agent 下，所有递归层级同时存活的子智能体总数，主 Agent 不计入。达到上限时，新的启动请求会被拒绝。 |
| `subagentDepthInvalid` | Enter a whole number of 0 or more. | 请输入不小于 0 的整数。 |
| `subagentCapacityInvalid` | Enter a whole number of 1 or more. | 请输入不小于 1 的整数。 |
| `subagentModelSelectionTitle` | Model selection | 模型选择 |
| `subagentModelSelectionToggle` | Allow agents to choose models for Subagents | 允许 Agent 为子智能体选择模型 |
| `subagentModelSelectionChoose` | When enabled, agents can choose a provider, model, and reasoning effort for each Subagent from the authorized models below. Changes apply immediately to every session. | 开启后，Agent 可以从下方授权模型中，为每个子智能体选择提供方、模型和推理强度。修改会立即对所有会话生效。 |
| `subagentModelSelectionAllowed` | Models agents may choose | Agent 可选择的模型 |
| `subagentModelSelectionLoading` | Loading models… | 正在加载模型… |
| `subagentModelSelectionLoadFailed` | Models could not be loaded. | 无法加载模型。 |
| `subagentModelSelectionRetry` | Retry | 重试 |
| `subagentModelSelectionPartial` | Some model providers could not be loaded; saved choices remain removable. | 部分模型提供方暂时无法加载；已保存的选择仍可移除。 |
| `subagentModelSelectionUnavailable` | Currently unavailable | 当前不可用 |
| `subagentModelSelectionUnavailableGroup` | Saved but currently unavailable | 已保存但当前不可用 |
| `subagentModelSelectionEmpty` | No model provider currently advertises a model. | 当前没有模型提供方公布模型。 |
| `subagentModelSelectionRequired` | Select at least one model before saving. | 保存前请至少选择一个模型。 |
| `subagentModelSelectionConflict` | Settings changed elsewhere. Discard your draft and try again. | 设置已在其他位置更新。请放弃修改后重试。 |
| `subagentModelSelectionOff` | Subagents use configured defaults or inherit the parent agent's model. Saved model choices are retained. | 关闭后，子智能体使用配置的默认模型或继承父 Agent 的模型；已选模型会保留。 |

## ui-settings-web-search (`packages/client/ui-settings-web-search/src/client/locales.ts`, 44 keys)

| Key | en | zh |
|---|---|---|
| `title` | Web search and fetch | 网页搜索与获取 |
| `description` | Choose the providers web search and web fetch use. | 选择网页搜索与网页获取使用的提供方。 |
| `searchSection` | Web search provider | 网页搜索提供方 |
| `fetchSection` | Web fetch provider | 网页获取提供方 |
| `providerDeepSeek` | DeepSeek Search API | DeepSeek Search API |
| `providerLegacy` | DeepSeek server-side search | DeepSeek 服务端搜索 |
| `legacyKeyHint` | Uses the signed-in account on account-model requests; otherwise uses this API key ({ref}), shared with Models by default. | 账号模型发起的请求使用已登录账号；其他请求使用此 API Key（{ref}），默认与「模型」页共用 |
| `maxUses` | Maximum searches per request | 单次请求最多搜索次数 |
| `maxUsesHint` | Maximum server-side searches per Messages request: a positive integer, default 5. | 每次 Messages 请求允许的服务端搜索次数上限，须为正整数，默认 5 |
| `invalidMaxUses` | Enter a positive integer, or leave blank to use the default. | 请填正整数；留空表示使用默认值 |
| `providerLocal` | Direct fetch | 本机直接获取 |
| `providerDeepSeekFetch` | DeepSeek Fetch API | DeepSeek Fetch API |
| `providerMissing` | {id} (not loaded) | {id}（未加载） |
| `providerAuto` | Automatic | 自动选择 |
| `searchAutoHint` | Follows the conversation's model: DeepSeek models use DeepSeek server-side search, which has no per-search charge; other models use DeepSeek Search API. | 跟随当前会话的模型：DeepSeek 模型使用 DeepSeek 服务端搜索，搜索不按次收费；其他模型使用 DeepSeek Search API。 |
| `providersFailed` | Couldn't load the provider list, so this menu may be incomplete. | 无法读取提供方列表，此菜单可能不完整 |
| `retry` | Retry | 重试 |
| `pluginProviderHint` | Configure this provider in its own plugin settings. | 请在该插件自己的设置中配置 |
| `credential` | API key | API Key |
| `baseUrl` | Base URL | Base URL |
| `baseUrlHint` | Include the API prefix. Leave blank to use the official address. The provider appends {path}. | 填写含 API 前缀的地址；留空时使用官方地址；程序追加 {path} |
| `apiKeyUnsetApi` | No key is configured. | 未配置密钥。 |
| `searchGuide` | Search & Fetch guide | 网页搜索与获取指南 |
| `searchGuideUrl` | https://api-docs.deepseek.com/guides/search | https://api-docs.deepseek.com/zh-cn/guides/search |
| `apiKeySet` | A key is configured. | 已配置密钥。 |
| `count` | Results per search | 每次搜索结果数 |
| `countHint` | Results returned per search: 1 to 50, default 10. | 每次搜索返回的结果条数，1–50，默认 10。 |
| `overridden` | Overridden | 已覆盖 |
| `reset` | Reset to default | 恢复默认 |
| `readOnly` | This deployment stores settings read-only. | 本部署的设置为只读。 |
| `unavailable` | This plugin is not loaded, so it cannot be configured right now. | 该插件当前未加载，暂时无法配置。 |
| `save` | Save | 保存 |
| `saving` | Saving… | 保存中… |
| `saveFailed` | The deployment did not accept these values; they were left for you to correct. | 本部署没有接受这些值，已保留供你修改。 |
| `invalidNumber` | Enter a number, or leave blank to use the default. | 请填数字；留空表示使用默认值。 |
| `invalidCount` | Enter an integer from 1 to 50, or leave blank to use the default. | 请填 1–50 的整数；留空表示使用默认值。 |
| `billing` | Billing | 计费方式 |
| `billingAuto` | Automatic | 自动 |
| `billingAutoHint` | Follows the conversation's DeepSeek account or API key; with other models, uses the API key first, then the signed-in account. | 跟随当前会话的 DeepSeek 账号或 API Key；会话用其他模型时，优先用 API Key，没有则用已登录账号。 |
| `billingAccount` | Signed-in DeepSeek account | 已登录的 DeepSeek 账号 |
| `billingAccountHint` | Requires signing in to DeepSeek. | 需要先登录 DeepSeek 账号。 |
| `billingApiKey` | DeepSeek API key | DeepSeek API Key |
| `billingApiKeyHint` | Uses the API key from the Models page; set one first. | 使用「模型」页配置的 API Key，需要先配置。 |
| `billingAdvancedOverride` | Overridden by {fields} | 已被 {fields} 覆盖 |

## ui-shortcuts (`packages/client/ui-shortcuts/src/client/locales.ts`, 56 keys)

| Key | en | zh |
|---|---|---|
| `edit-label` | Edit shortcut for {command} | 修改{command}快捷键 |
| `record` | Press a shortcut | 按下快捷键 |
| `record-help` | Release the keys to save. Tab moves between actions; Esc cancels. | 松开组合键即保存。Tab 切换操作，Esc 退出录键。 |
| `web-help` | Browser combinations: Mod+/, Mod+Shift+,, Mod+Shift+.. Mod is Command on Mac and Ctrl elsewhere. | 浏览器可用组合：Mod+/、Mod+Shift+,、Mod+Shift+.。Mod 在 Mac 上为 Command，其他系统为 Ctrl。 |
| `unsupported-key` | This key is not supported. | 暂不支持这个按键。 |
| `reserved` | This combination is reserved for system or text editing actions. | 此组合由系统或文本编辑操作保留。 |
| `modifier-required` | Include Command, Ctrl, or Alt in the combination. | 请同时按下 Command、Ctrl 或 Alt 修饰键。 |
| `too-many-keys` | Hold at most two non-modifier keys. Release the keys to try again. | 最多同时按下两个非修饰键。请松开后重试。 |
| `macos-web-help` | Use Command+/, Command+,, Command+Backslash, Control+Backquote, Command+Option+key, or Command+Shift+key. Combinations with three or four distinct modifiers are also supported. Browser or system shortcuts may not reach the page. | 可设置 Command+/、Command+,、Command+反斜杠、Control+反引号、Command+Option+按键或 Command+Shift+按键。也支持三个或四个不同修饰键的组合。浏览器或系统占用的组合可能无法送达页面。 |
| `windows-web-help` | Use Ctrl+/, Ctrl+,, Ctrl+Alt+key, or Ctrl+Shift+key. Combinations with three or four distinct modifiers are also supported. Browser or system shortcuts may not reach the page. | 可设置 Ctrl+/、Ctrl+,、Ctrl+Alt+按键或 Ctrl+Shift+按键。也支持三个或四个不同修饰键的组合。浏览器或系统占用的组合可能无法送达页面。 |
| `unsupported-browser` | This browser does not support this combination yet. | 此浏览器暂不支持该组合。 |
| `conflict` | Already used by “{commands}” | 已被「{commands}」占用 |
| `saved` | Modified | 已修改 |
| `clear` | Remove | 移除 |
| `retry-save` | Retry save | 重试保存 |
| `reset` | Restore default | 恢复默认 |
| `reset-all` | Restore all defaults | 恢复全部默认 |
| `modified-count` | {count} customized | {count} 项已自定义 |
| `reset-title` | Restore all default shortcuts? | 恢复全部默认快捷键？ |
| `reset-description` | Restore the default shortcuts for this platform. All modified or removed shortcuts will be restored. Other platforms are unaffected. | 将恢复当前平台的默认快捷键。你修改或移除的快捷键都会恢复，其他平台不受影响。 |
| `cancel` | Cancel | 取消 |
| `reset-saved` | Default shortcuts restored | 已恢复默认快捷键 |
| `close-confirmation` | Close confirmation | 关闭确认 |
| `reset-failed` | Could not restore defaults. Your shortcuts are unchanged. Please retry. | 恢复默认失败。原快捷键已保留，请重试。 |
| `review` | I have reviewed the latest configuration | 已核对最新配置 |
| `stale` | Shortcut configuration or available commands changed. Review the latest bindings before saving. | 快捷键配置或可用命令已更新。请核对最新键位后再保存。 |
| `write-failed` | Could not save. Your previous shortcuts and current draft are preserved. Please retry. | 保存失败。原快捷键和当前草稿已保留，请重试。 |
| `not-ready` | Shortcuts are not ready. Please try again. | 快捷键尚未准备好，请稍后重试。 |
| `read` | Could not read {location}. Check access permissions, then {reload}. | 无法读取 {location}。请检查访问权限后{reload}。 |
| `invalid` | Shortcut configuration in {location} is damaged. Back up and repair this configuration, then {reload}. | {location} 的快捷键配置内容损坏。请先备份并修复该配置，然后{reload}。 |
| `future` | Shortcut configuration in {location} was created by a newer version. Upgrade Harness and try again. | {location} 的快捷键配置由更新版本创建。请升级 Harness 后重试。 |
| `web-document` | this site’s localStorage entry dsh.keybindings.v1 | 当前网站本地存储中的 dsh.keybindings.v1 |
| `desktop-document` | userData/keybindings.json | userData/keybindings.json |
| `web-reload` | reload the page | 刷新页面 |
| `desktop-reload` | restart Harness | 重新启动 Harness |
| `using-defaults` | Default bindings are active. | 当前使用默认键位。 |
| `using-accepted` | The last successfully read bindings remain active. | 当前继续使用上次读取成功的键位。 |
| `native-failed` | Could not protect desktop key recording. Exit recording and try again. | 无法启用桌面录键保护，请关闭后重试。 |
| `global-hint` | Open from anywhere | 全局唤起查看 |
| `clear-search` | Clear search | 清空搜索 |
| `title` | Keyboard shortcuts | 快捷键 |
| `open` | Open keyboard shortcuts | 快捷键速查 |
| `settings` | Keyboard shortcuts | 快捷键 |
| `view` | Edit shortcuts | 编辑快捷键 |
| `description` | View and edit available shortcuts and input actions | 查看和编辑当前可用的快捷键和输入操作 |
| `search` | Search shortcuts | 搜索快捷键 |
| `close` | Close keyboard shortcuts | 关闭快捷键 |
| `application` | Application | 应用操作 |
| `input` | Message input | 消息输入 |
| `menus` | Menus and dialogs | 菜单与弹层 |
| `approval` | Approval area | 审批区域 |
| `unbound` | No shortcut | 暂无快捷键 |
| `empty` | No matching shortcuts | 没有匹配的快捷键 |
| `move` | Move menu selection | 移动菜单选择 |
| `select` | Select menu item | 选择菜单项 |
| `dismiss` | Close menu or top dialog | 关闭菜单或顶层弹窗 |

## ui-sidebar-browser (`packages/client/ui-sidebar-browser/src/client/locales.ts`, 26 keys)

| Key | en | zh |
|---|---|---|
| `type.label` | Browser | 浏览器 |
| `guide.title` | Browser | 浏览器 |
| `guide.description` | Browse web pages | 浏览网页 |
| `shortcut.noSession` | Open a session first | 请先打开一个会话 |
| `address.placeholder` | Enter an HTTP(S) address | 输入 HTTP(S) 地址 |
| `address.changed` | URL changed | URL 已变化 |
| `back` | Back | 后退 |
| `forward` | Forward | 前进 |
| `reload` | Reload | 刷新 |
| `go` | Go | 前往 |
| `external` | Open in system browser | 在系统浏览器中打开 |
| `sandbox.disable` | Disable sandbox restrictions | 关闭沙箱限制 |
| `sandbox.enable` | Restore sandbox restrictions | 恢复沙箱限制 |
| `sandbox.warning` | Sandbox restrictions are disabled; the page can navigate the top-level app and use downloads, modal dialogs, and input locks. | 沙箱限制已关闭；页面可以导航顶层应用，并使用下载、模态对话框与输入锁定。 |
| `start` | Enter an HTTP(S) address to start browsing | 输入 HTTP(S) 地址开始浏览 |
| `loading` | Opening… | 正在打开… |
| `restore.previous` | Previously opened | 上次打开 |
| `restore.action` | Restore page | 恢复页面 |
| `error.empty` | Enter an address. | 请输入地址。 |
| `error.invalid` | That address is invalid or too long. | 这个地址无效或过长。 |
| `error.protocol` | Only HTTP and HTTPS addresses are supported; use Document Preview for local files. | 只支持 HTTP 和 HTTPS 地址；本地文件请使用文档预览。 |
| `error.credentials` | Addresses cannot contain a username or password. | 地址不能包含用户名或密码。 |
| `error.application-origin` | The embedded browser cannot open the DSH application itself. | 不能在嵌入浏览器中打开 DSH 应用自身。 |
| `load.failed` | The page could not load; reload or open it in the system browser. | 页面加载失败；请刷新重试或在系统浏览器中打开。 |
| `load.failed.detail` | Page load failed ({code}): {description} | 页面加载失败 ({code}): {description} |
| `address.unknown` | The page navigated; this carrier cannot read its new URL. | 页面已跳转；当前载体无法读取新的 URL。 |

## ui-sidebar-documentpreview (`packages/client/ui-sidebar-documentpreview/src/client/locales.ts`, 22 keys)

| Key | en | zh |
|---|---|---|
| `loading` | Rendering document... | 文档渲染中... |
| `loadMore` | Load more | 加载更多 |
| `changed` | The file has changed, showing the previous content. | 文件已更新，当前显示为旧内容 |
| `reloadNow` | Reload | 重新载入 |
| `reload` | Read the file again | 重新读取文件 |
| `autoRefresh` | Auto refresh | 自动刷新 |
| `autoRefresh.enable` | Enable auto refresh | 开启自动刷新 |
| `autoRefresh.disable` | Disable auto refresh | 关闭自动刷新 |
| `wrap.enable` | Turn on line wrap | 自动换行 |
| `wrap.disable` | Turn off line wrap | 取消换行 |
| `wrap.aria` | Line wrap | 自动换行 |
| `openWith` | Open with | 打开方式 |
| `viewer.text` | Plain text | 纯文本 |
| `resourceUnavailable` | The file resource service is unavailable. | 文件资源服务不可用 |
| `rendererUnavailable` | The {name} preview is unavailable. | 预览器 {name} 不可用 |
| `unsupportedFile` | Preview is not available for this file type yet. | 该格式文件暂时无法预览 |
| `error.notFound` | File not found. It may have been moved or deleted. | 文件不存在，可能已被移动或删除 |
| `error.tooLarge` | This page exceeds the {limit} limit and cannot be read. | 单页内容超过 {limit} 上限，无法读取 |
| `error.notText` | Preview is not available for this file type yet. | 该格式文件暂时无法预览 |
| `error.notRegularFile` | Not a regular file, nothing to display. | 该路径不是普通文件，没有可显示的内容 |
| `error.unavailable` | Read failed: {message} | 读取失败：{message} |
| `retry` | Retry | 重试 |

## ui-sidebar-files (`packages/client/ui-sidebar-files/src/client/locales.ts`, 53 keys)

| Key | en | zh |
|---|---|---|
| `shortcut.noSession` | Select a session first | 请先选择会话 |
| `type.label` | Files | 文件 |
| `guide.title` | Workspace files | 工作区文件 |
| `guide.description` | Browse files in this session's workspace | 浏览会话工作区的文件 |
| `loading` | Reading… | 正在读取… |
| `empty` | Empty directory | 空目录 |
| `emptyHidden` | Hidden entries are not shown | 隐藏项未显示 |
| `truncated` | Too many entries, showing only some of them. | 条目太多，只显示了一部分。 |
| `noWorkspace` | This session has no workspace directory. | 这个会话没有工作区目录。 |
| `reload` | Reload | 重新读取 |
| `autoRefresh` | Auto refresh | 自动刷新 |
| `autoRefresh.enable` | Enable auto refresh | 开启自动刷新 |
| `autoRefresh.disable` | Disable auto refresh | 关闭自动刷新 |
| `entry.other` | Not a file or a directory, so it cannot be opened. | 这不是文件或目录，没法打开。 |
| `entry.noViewer` | No viewer can open this file. | 没有可以打开此文件的查看器。 |
| `navigator.show` | Show file tree | 显示文件树 |
| `navigator.hide` | Hide file tree | 隐藏文件树 |
| `navigator.resize` | Resize file tree | 调整文件树宽度 |
| `error.notFound` | That directory is gone. It may have been moved or deleted. | 这个目录不在了。可能已被移动或删除。 |
| `error.outsideWorkspace` | That directory is outside the workspace, so the sidebar will not read it. | 这个目录在工作区之外，侧栏不会读取它。 |
| `error.notDirectory` | That is not a directory. | 这不是一个目录。 |
| `error.unavailable` | Read failed: {message} | 读取失败：{message} |
| `search.placeholder` | Search files | 搜索文件 |
| `search.settings` | Search settings | 搜索设置 |
| `search.clear` | Clear search | 清空搜索 |
| `search.showHidden` | Show hidden entries | 显示隐藏项 |
| `search.results` | Results: {count} | {count} 个结果 |
| `search.empty` | No matches | 没有匹配项 |
| `search.emptyHint.hidden` | Hidden entries are not shown. | 隐藏项不会显示。 |
| `search.emptyHint.excluded` | Excluded files and directories are not shown. | 排除的文件和目录不会显示。 |
| `search.emptyHint.both` | Hidden entries and excluded files and directories are not shown. | 隐藏项以及排除的文件和目录不会显示。 |
| `search.emptyHint.ignored` | Files and directories ignored by ignore files such as .gitignore are not shown. | 被忽略文件（如 .gitignore）忽略的文件和目录不会显示。 |
| `search.emptyHint.hiddenIgnored` | Hidden entries, and files and directories ignored by ignore files such as .gitignore, are not shown. | 隐藏项，以及被忽略文件（如 .gitignore）忽略的文件和目录不会显示。 |
| `search.emptyHint.excludedIgnored` | Excluded files and directories, and those ignored by ignore files such as .gitignore, are not shown. | 排除的文件和目录，以及被忽略文件（如 .gitignore）忽略的文件和目录不会显示。 |
| `search.emptyHint.all` | Hidden entries, excluded files and directories, and those ignored by ignore files such as .gitignore, are not shown. | 隐藏项、排除的文件和目录，以及被忽略文件（如 .gitignore）忽略的文件和目录不会显示。 |
| `search.emptyHint.label` | Why there are no matches | 为什么没有匹配项 |
| `search.truncated` | Showing only the first {count} results. Narrow the search to see the rest. | 只显示前 {count} 个结果，请缩小搜索范围。 |
| `search.incomplete` | The search passed its file limit, or some directories could not be read, so results may be incomplete. | 文件数超过搜索上限，或部分目录未能读取，因此结果可能不完整。 |
| `search.failed` | Search failed: {message} | 搜索失败：{message} |
| `search.retry` | Retry | 重试 |
| `settings.title` | Excluded files and directories | 排除的文件和目录 |
| `settings.description` | Only affects search results, not the file tree. | 只影响搜索结果，不影响文件树。 |
| `settings.respectGitignore` | Respect ignore files (.gitignore, etc.) | 尊重忽略文件（.gitignore 等） |
| `settings.add` | Add file or directory | 添加文件或目录 |
| `settings.close` | Close | 关闭 |
| `settings.restore` | Restore default list | 还原默认列表 |
| `settings.remove` | Remove {path} | 删除 {path} |
| `settings.toggle` | Exclude {path} | 排除 {path} |
| `settings.invalid.empty` | Enter a name or relative path. | 请输入名称或相对路径。 |
| `settings.invalid.nul` | The path cannot contain a NUL character. | 路径不能包含 NUL 字符。 |
| `settings.invalid.absolute` | Use a path relative to the workspace. | 请使用相对于工作区的路径。 |
| `settings.invalid.parent` | The path cannot contain . or .. segments. | 路径不能包含 . 或 .. 段。 |
| `settings.invalid.glob` | The path cannot contain wildcards * ? [ ] { } !. | 路径不能包含通配符 * ? [ ] { } !。 |

## ui-sidebar-right (`packages/client/ui-sidebar-right/src/client/locales.ts`, 38 keys)

| Key | en | zh |
|---|---|---|
| `menu.close` | Close | 关闭 |
| `menu.closeOthers` | Close Other Tabs | 关闭其他标签页 |
| `menu.closeRight` | Close Tabs to the Right | 关闭右侧标签页 |
| `command.close` | Close current page or window | 关闭当前页面／窗口 |
| `command.refresh` | Refresh current page | 刷新当前页面 |
| `command.noRefresh` | This page cannot be refreshed | 当前页面不支持刷新 |
| `command.toggle` | Toggle right sidebar | 展开／收起右侧栏 |
| `command.fullscreen` | Toggle panel fullscreen | 面板全屏／退出全屏 |
| `command.noSession` | Select a session first | 请先选择会话 |
| `command.noFocus` | Focus a right sidebar pane first | 请先聚焦右侧面板 |
| `command.stale` | The page changed; focus it again | 页面已切换，请重新聚焦 |
| `command.collapsed` | Expand the right sidebar first | 请先展开右侧栏 |
| `command.float` | This action is unavailable in a floating panel | 浮动面板不支持此操作 |
| `command.empty` | Open a page first | 请先打开页面 |
| `command.budget` | Two panes is the limit | 已达两格上限 |
| `command.width` | Not enough width to split, widen the sidebar | 栏宽不足，拖宽侧边栏后再分栏 |
| `chrome.expand` | Open sidebar | 打开侧边栏 |
| `chrome.expandAria` | Open right sidebar | 打开右侧边栏 |
| `chrome.collapse` | Collapse sidebar | 收起侧边栏 |
| `chrome.collapseAria` | Collapse right sidebar | 收起右侧边栏 |
| `chrome.toFullscreen` | Fullscreen | 全屏 |
| `chrome.exitFullscreen` | Exit fullscreen | 退出全屏 |
| `dock.emptyPane` | Empty pane | 空面板 |
| `dock.splitPane` | Split | 分栏 |
| `dock.splitPaneDisabled` | Two panes is the limit | 已达两格上限 |
| `dock.splitPaneNarrow` | Not enough width to split, widen the sidebar | 栏宽不足，拖宽侧边栏后再分栏 |
| `dock.closeTab` | Close | 关闭 |
| `dock.addTab` | New tab | 新标签页 |
| `dock.dockFloat` | Send back to the sidebar | 收回到侧边栏 |
| `dock.closeFloat` | Close | 关闭 |
| `dock.drop.center` | Move here | 移到这里 |
| `dock.drop.left` | Add left split | 左分栏 |
| `dock.drop.right` | Add right split | 右分栏 |
| `dock.drop.top` | Add top split | 上分栏 |
| `dock.drop.bottom` | Add bottom split | 下分栏 |
| `tab.guide.title` | Start | 开始 |
| `tab.guide.more` | More tools | 更多工具 |
| `tab.unavailable` | Nothing here can view this kind of content yet. | 这类内容还没有可用的查看方式。 |

## ui-sidebar-terminal (`packages/client/ui-sidebar-terminal/src/client/locales.ts`, 33 keys)

| Key | en | zh |
|---|---|---|
| `shortcut.noSession` | Select a session first | 请先选择会话 |
| `recoveryFailed` | Terminal recovery failed: {message} | 恢复终端失败：{message} |
| `retryRecovery` | Retry terminal recovery | 重试恢复终端 |
| `shell` | Choose shell | 选择 Shell |
| `shellLoading` | Loading shells… | 正在读取 Shell… |
| `shellEmpty` | No shells available | 没有可用的 Shell |
| `description` | Run commands in the Session workspace | 在会话工作区运行命令 |
| `title` | Terminal | 终端 |
| `new` | New terminal | 新建终端 |
| `loading` | Reading terminal environment… | 正在读取终端环境… |
| `creating` | Starting… | 正在启动… |
| `connecting` | Connecting… | 正在连接… |
| `disconnected` | Disconnected. | 连接已断开。 |
| `reconnect` | Reconnect | 重新连接 |
| `readonly` | This view is read-only. | 此页面当前只读。 |
| `control` | Take control | 接管输入 |
| `closed` | Terminal closed. | 终端已关闭。 |
| `exited` | Process exited ({code}) | 进程已退出（{code}） |
| `failed` | Terminal error: {message} | 终端错误：{message} |
| `rename` | Terminal name | 终端名称 |
| `unavailable` | Unavailable | 不可用 |
| `retry` | Retry | 重试 |
| `cleanupFailed` | Terminal “{title}” could not be ended: {message} | 终端「{title}」未能结束：{message} |
| `missingTerminal` | This terminal no longer exists. Open a new terminal. | 此终端已不存在，请新建终端。 |
| `inputFull` | The input buffer is full. Reconnect and try again. | 输入缓冲区已满，请重新连接后重试。 |
| `attachmentEnded` | The terminal connection ended. Reconnect to continue. | 终端连接已结束，请重新连接。 |
| `invalidOutput` | The terminal screen could not be received. Reconnect to recover it. | 终端画面传输异常，请重新连接。 |
| `terminalLimit` | The terminal limit has been reached. Close unused terminals and try again. Exited terminals also count toward the limit. | 终端数量已达上限，请关闭不用的终端后重试。已退出的终端也计入数量。 |
| `badge.agent` | Agent | Agent |
| `badge.agentHint` | Opened by the agent. Typing here takes over; the agent can then only read it. | 由 Agent 打开。你一输入就由你接管，Agent 之后只能读取。 |
| `badge.sandbox` | Sandbox | 沙箱 |
| `badge.readOnlyHint` | Commands run in the agent's read-only sandbox, including commands you type here. | 命令在 Agent 的只读沙箱里运行，包括你在这里输入的命令。 |
| `badge.workspaceWriteHint` | Commands run in the agent's workspace sandbox, including commands you type here. | 命令在 Agent 的工作区沙箱里运行，包括你在这里输入的命令。 |

## ui-sidebar (`packages/client/ui-sidebar/src/client/locales.ts`, 10 keys)

| Key | en | zh |
|---|---|---|
| `panels.unpinTooltip` | Unpin from left sidebar | 从左侧栏取消固定 |
| `panels.unpin` | Unpin {name} from sidebar | 从侧边栏取消固定{name} |
| `session.new` | New Session | 新会话 |
| `session.new.label` | New session | 新建会话 |
| `toggle.open` | Open sidebar | 打开侧边栏 |
| `toggle.collapse` | Collapse sidebar | 收起侧边栏 |
| `panels.label` | Global panels | 全局面板 |
| `navigation.label` | Navigation | 导航 |
| `panels.more` | More | 更多 |
| `version.copied` | Version copied | 版本号复制成功 |

## ui-skill (`packages/client/ui-skill/src/client/locales.ts`, 8 keys)

| Key | en | zh |
|---|---|---|
| `row.title` | Skill | 加载技能 |
| `row.running` | Loading skill | 正在加载 skill |
| `row.preparing` | Preparing to load a skill | 准备加载技能 |
| `row.failed` | Skill load failed | skill 加载失败 |
| `row.stopped` | Skill load stopped | skill 加载已中止 |
| `row.instructions` | Instructions | 说明 |
| `row.inspect` | Inspect | 查看 |
| `menu.userOnly` | user-only | 仅用户 |

## ui-subagent (`packages/client/ui-subagent/src/client/locales.ts`, 46 keys)

| Key | en | zh |
|---|---|---|
| `section.title` | Subagents | 子智能体 |
| `indicator.running` | Subagents running: {count} | {count} 个子智能体运行中 |
| `progress.completed` | {count} completed | {count} 已完成 |
| `progress.active` | {count} in progress | {count} 进行中 |
| `progress.inactive` | {count} not running | {count} 未运行 |
| `progress.external` | {count} external | {count} 外部任务 |
| `list.more` | Show {count} more | 显示其余 {count} 个 |
| `list.less` | Show less | 收起 |
| `list.foldName` | {label} (subagents) | {label}（子智能体） |
| `duration.seconds` | {seconds}s | {seconds}秒 |
| `duration.minutes` | {minutes}m {seconds}s | {minutes}分{seconds}秒 |
| `duration.hours` | {hours}h {minutes}m {seconds}s | {hours}小时{minutes}分{seconds}秒 |
| `duration.days` | {days}d | {days}天 |
| `duration.daysHours` | {days}d {hours}h | {days}天{hours}小时 |
| `duration.months` | ~{months}mo | 约{months}个月 |
| `duration.monthsDays` | ~{months}mo {days}d | 约{months}个月{days}天 |
| `duration.years` | ~{years}y | 约{years}年 |
| `duration.yearsMonths` | ~{years}y {months}mo | 约{years}年{months}个月 |
| `duration.exactDays` | {days}d {hours}h {minutes}m {seconds}s | {days}天{hours}小时{minutes}分{seconds}秒 |
| `tokens.thousand` | {value}K | {value}K |
| `tokens.million` | {value}M | {value}M |
| `tokens.total` | {value} tok | {value} tok |
| `hover.owner` | Owner: {name} | 负责人：{name} |
| `loading.label` | Loading subagents… | 正在加载子智能体… |
| `load.idle` | Subagents not loaded | 尚未加载子智能体 |
| `load.error` | Unable to load subagents | 无法加载子智能体 |
| `retry` | Retry | 重试 |
| `mode.external` | External task | 外部任务 |
| `mode.oneShot` | one-shot | 一次性 |
| `mode.continuable` | continuable | 可继续 |
| `mode.unknown` | unknown mode | 模式未知 |
| `readonly.unknown.body` | Read the child session to determine whether it can be continued. | 读取子会话后才能确定是否可继续。 |
| `activity.running` | running | 正在运行 |
| `activity.completed` | completed | 已完成 |
| `activity.inactive` | not running | 当前未运行 |
| `branch.collapse` | Collapse {label} descendants | 收起 {label} 的下级子智能体 |
| `branch.expand` | Expand {label} descendants | 展开 {label} 的下级子智能体 |
| `switcher.aria` | Switch subagent: {title} | 切换子智能体：{title} |
| `tree.aria` | Subagent sessions | 子智能体会话 |
| `open.sidebar` | Open in sidebar | 在侧边栏打开 |
| `open.floatWindow` | Open in floating panel | 在浮窗中打开 |
| `open.sidebar.aria` | Open {label} in sidebar | 在侧边栏打开 {label} |
| `sidebar.chat` | Chat | 聊天 |
| `readonly.oneShot.title` | One-shot subagent record | 一次性子智能体记录 |
| `readonly.title` | This subagent is read-only for now | 此子智能体暂时只读 |
| `readonly.oneShot.body` | One-shot tasks do not accept follow-ups; review the full execution record here. | 一次性任务不支持后续消息，可在这里查看完整执行记录。 |

## ui-theme (`packages/client/ui-theme/src/client/locales.ts`, 25 keys)

| Key | en | zh |
|---|---|---|
| `appearance.title` | Appearance | 外观 |
| `appearance.light` | Light | 浅色 |
| `appearance.dark` | Dark | 深色 |
| `appearance.system` | System | 跟随系统 |
| `fontSize.text.title` | Font size | 字号大小 |
| `fontSize.text.description` | Only affects conversation content | 仅影响会话内容的字号 |
| `fontSize.text.increase` | Increase font size | 增大字号 |
| `fontSize.text.decrease` | Decrease font size | 减小字号 |
| `fontSize.code.title` | Code font size | 代码字号 |
| `fontSize.code.description` | Used for code blocks, inline code, and tool output | 用于代码块、行内代码与工具输出 |
| `fontSize.code.increase` | Increase code font size | 增大代码字号 |
| `fontSize.code.decrease` | Decrease code font size | 减小代码字号 |
| `fontSize.terminal.title` | Terminal font size | 终端字号 |
| `fontSize.terminal.description` | Used for the sidebar terminal | 用于侧栏终端 |
| `fontSize.terminal.increase` | Increase terminal font size | 增大终端字号 |
| `fontSize.terminal.decrease` | Decrease terminal font size | 减小终端字号 |
| `fontSize.unit` | px | px |
| `fontFamily.text.title` | Text font | 正文字体 |
| `fontFamily.text.description` | Used for the interface and conversation text. Separate fonts with commas; leave empty for the default | 用于界面与会话正文。多个字体用逗号分隔，留空使用默认字体 |
| `fontFamily.code.title` | Code font | 代码字体 |
| `fontFamily.code.description` | Used for code blocks, inline code, and tool output. Separate fonts with commas; leave empty for the default | 用于代码块、行内代码与工具输出。多个字体用逗号分隔，留空使用默认字体 |
| `fontFamily.terminal.title` | Terminal font | 终端字体 |
| `fontFamily.terminal.description` | Used for the sidebar terminal. Separate fonts with commas; leave empty for the default | 用于侧栏终端。多个字体用逗号分隔，留空使用默认字体 |
| `fontFamily.placeholder` | Default | 默认 |
| `fontSize.more` | More font settings | 更多字体设置 |

## ui-trajectory (`packages/client/ui-trajectory/src/client/locales.ts`, 199 keys)

| Key | en | zh |
|---|---|---|
| `view.trajectory` | Trajectory | 轨迹 |
| `toolbar.aria` | Trajectory toolbar | 轨迹工具栏 |
| `toolbar.duration` | Duration | 时长 |
| `toolbar.useActualDuration` | Use actual duration | 使用实际时长 |
| `toolbar.useEqualWidth` | Use equal-width operations | 使用等宽操作 |
| `toolbar.actualTime` | Actual time | 实际时间 |
| `toolbar.turns` | Turns | 轮次 |
| `toolbar.expandTurns` | Expand turns | 展开所有轮次 |
| `toolbar.collapseTurns` | Collapse turns | 收起所有轮次 |
| `toolbar.calls` | Calls | 调用 |
| `toolbar.expandCalls` | Expand calls | 展开所有调用 |
| `toolbar.collapseCalls` | Collapse calls | 收起所有调用 |
| `toolbar.subCalls` | Subcalls | 子调用 |
| `toolbar.expandSubCalls` | Expand subcalls | 展开所有子调用 |
| `toolbar.collapseSubCalls` | Collapse subcalls | 收起所有子调用 |
| `toolbar.search` | Search trajectory | 搜索轨迹 |
| `toolbar.searchPlaceholder` | Search | 搜索 |
| `kind.system` | SYSTEM | 系统 |
| `kind.user` | USER | 用户 |
| `kind.context` | CONTEXT | 上下文 |
| `kind.compacted` | COMPACTED | 已压缩 |
| `kind.message` | Message | 消息 |
| `kind.assistant` | ASSISTANT | 助手 |
| `kind.tool` | TOOL | 工具 |
| `kind.subtool` | SUBTOOL | 子工具 |
| `kind.sub` | Sub | 子项 |
| `column.input` | Input | 输入 |
| `column.output` | Output | 输出 |
| `column.think` | Think | 思考 |
| `column.time` | Time | 时间 |
| `column.model` | Model | 模型 |
| `column.tools` | Tools | 工具 |
| `turn.label` | Turn {turn} | 第 {turn} 轮 |
| `section.betweenTurns` | Between turns | 轮次之间 |
| `group.message` | Message | 消息 |
| `group.step` | Step {step} | 第 {step} 步 |
| `group.compaction` | Compaction {seq} | 压缩 {seq} |
| `status.failed` | Failed | 失败 |
| `status.pending` | Pending | 等待中 |
| `status.completed` | Completed | 已完成 |
| `timing.notAvailable` | Not available | 不可用 |
| `timing.notRecorded` | Not recorded | 未记录 |
| `timing.stepStartUnavailable` | Step start unavailable | 步骤开始时间不可用 |
| `timing.firstTokenUnavailable` | First token unavailable | 首 token 时间不可用 |
| `timing.usageUnavailable` | Usage unavailable | 用量不可用 |
| `timing.outputTokensUnavailable` | Output tokens unavailable | 输出 token 数不可用 |
| `timing.durationTooShort` | Duration too short | 时长过短 |
| `timing.showLocalTime` | Show local time | 显示本地时间 |
| `timing.showUnixTimestamp` | Show Unix timestamp | 显示 Unix 时间戳 |
| `timing.started` | Started | 开始时间 |
| `timing.totalDuration` | Total duration | 总时长 |
| `timing.ttft` | TTFT | 首 token 延迟 |
| `timing.generation` | Generation | 生成 |
| `timing.throughput` | Throughput | 吞吐量 |
| `timing.duration` | Duration | 时长 |
| `timing.source` | Timing source | 计时来源 |
| `timing.sessionTimestamps` | Session timestamps | 会话时间戳 |
| `timing.sessionTimestampsRunning` | Session timestamps (running) | 会话时间戳（运行中） |
| `timing.request` | Request Timing | 请求计时 |
| `unit.milliseconds` | {value} ms | {value} 毫秒 |
| `unit.seconds` | {value} s | {value} 秒 |
| `unit.tokens` | {value} tok | {value} tok |
| `unit.tokensPerSecond` | {value} tok/s | {value} tok/s |
| `usage.tokens` | Tokens | Token |
| `usage.reasoning` | Reasoning | 推理 |
| `usage.content` | Content | 内容 |
| `usage.notReported` | Usage not reported | 未报告用量 |
| `usage.input` | Input | 输入 |
| `usage.cached` | Cached | 缓存读取 |
| `usage.cacheCreated` | Cache created | 缓存写入 |
| `usage.other` | Other | 其他 |
| `usage.output` | Output | 输出 |
| `usage.thisRequest` | This request | 本次请求 |
| `usage.sessionCumulative` | Session cumulative | 会话累计 |
| `options.notRecorded` | Options not recorded | 未记录选项 |
| `options.json` | Request options JSON | 请求选项 JSON |
| `source.unknown` | Unknown | 未知 |
| `source.user` | User | 用户 |
| `source.plugin` | Plugin | 插件 |
| `source.pluginNamed` | Plugin · {plugin} | 插件 · {plugin} |
| `source.goal` | Goal | 目标 |
| `source.goalRound` | Goal · Round {round} | 目标 · Round {round} |
| `source.notRecorded` | Source not recorded | 未记录来源 |
| `source.messageJson` | Message source JSON | 消息来源 JSON |
| `tab.summary` | Summary | 概述 |
| `tab.rawOutput` | Raw Output | 原始输出 |
| `tab.preview` | Preview | 预览 |
| `tab.raw` | Raw | 原始内容 |
| `tab.source` | Source | 来源 |
| `tab.payload` | Payload | 参数 |
| `tab.result` | Result | 结果 |
| `tab.schema` | Schema | Schema |
| `tab.timing` | Timing | 计时 |
| `tab.diff` | Diff | 差异 |
| `tab.systemPrompt` | System Prompt | 系统提示词 |
| `tab.tools` | Tools | 工具 |
| `tab.options` | Options | 选项 |
| `tab.usage` | Usage | 用量 |
| `record.toolCallOnly` | (tool call only) | （仅工具调用） |
| `record.noContent` | No content | 无内容 |
| `record.noPayload` | No payload captured | 未捕获参数 |
| `record.noResult` | No result captured | 未捕获结果 |
| `record.noOutput` | No output | 无输出 |
| `record.schemaUnavailable` | Schema unavailable | Schema 不可用 |
| `record.parameters` | Parameters | 参数 |
| `record.resultJson` | Result JSON | 结果 JSON |
| `record.rawResult` | Raw result | 原始结果 |
| `record.renderedResult` | Rendered result | 渲染结果 |
| `record.rawResultUnavailable` | Raw results are only available for live tool calls | 原始结果仅在实时工具调用中可用 |
| `record.json` | JSON | JSON |
| `record.parametersJson` | parameters JSON | 参数 JSON |
| `record.namedParametersJson` | {name} parameters JSON | {name} 参数 JSON |
| `record.payloadJson` | Payload JSON | 参数 JSON |
| `record.outputJson` | Result JSON | 结果 JSON |
| `record.thinking` | Thinking | 思考 |
| `record.wrapLines` | Wrap lines | 自动换行 |
| `code.source` | Code | 代码 |
| `code.output` | Output | 输出 |
| `code.copySource` | Copy code | 复制代码 |
| `code.copyOutput` | Copy output | 复制输出 |
| `code.originalJson` | Original JSON | 原始 JSON |
| `code.running` | Running… | 执行中… |
| `record.systemPromptMissing` | No system prompt in this request | 本次请求没有系统提示词 |
| `record.toolsMissing` | No tools in this request | 本次请求没有工具 |
| `record.systemPrompt` | System Prompt | 系统提示词 |
| `record.tools` | Tools | 工具 |
| `block.openSummary` | Open Block #{index} tool call summary | 打开第 {index} 个块的工具调用概述 |
| `block.openSummaryTitle` | Open tool call summary | 打开工具调用概述 |
| `block.label` | Block #{index} {type} | 块 #{index} {type} |
| `history.loadingTrajectory` | Loading trajectory… | 正在加载轨迹… |
| `history.loadingEarlier` | Loading earlier history… | 正在加载更早的历史… |
| `history.loadingEarlierAria` | Loading earlier history… | 正在加载更早的历史… |
| `history.loadEarlier` | Load earlier history | 加载更早的历史 |
| `history.clickToLoadEarlier` | Click to load earlier history | 点击加载更早的历史 |
| `request.label` | Request #{request} | 请求 #{request} |
| `request.labelCompaction` | Request #{request} · Compaction | 请求 #{request} · 压缩 |
| `request.compaction` | Compaction · {section} | 压缩 · {section} |
| `request.compactionPurpose` | Compaction | 压缩 |
| `request.retryProgress` | {retry} of {maximum} | {retry}/{maximum} |
| `request.collapsedSummary` | Collapsed {kind} summary, {summary} | 已收起的{kind}概述，{summary} |
| `request.collapsedTurn` | turn | 轮次 |
| `request.collapsedAssistant` | assistant | 助手 |
| `request.collapsedTool` | subcalls | 子调用 |
| `request.rowAria` | {request}{kind}, {content} | {request}{kind}，{content} |
| `request.rowPrefix` | Request {request},  | 请求 {request}， |
| `request.rowAriaCompaction` | Request {request}, compaction | 请求 {request}，压缩 |
| `request.noContent` | no content | 无内容 |
| `summary.toolCalls.one` | {count} tool call | {count} 个工具调用 |
| `summary.toolCalls.other` | {count} tool calls | {count} 个工具调用 |
| `summary.steps.one` | {count} step | {count} 个步骤 |
| `summary.steps.other` | {count} steps | {count} 个步骤 |
| `details.event` | Event details | 事件详情 |
| `details.resize` | Resize event details | 调整事件详情宽度 |
| `details.resizeTitle` | Drag to resize. Double-click to reset. | 拖动调整大小；双击恢复默认值。 |
| `details.close` | Close details | 关闭详情 |
| `details.status` | Status | 状态 |
| `details.purpose` | Purpose | 用途 |
| `details.provider` | Provider | 提供方 |
| `details.model` | Model | 模型 |
| `details.toolCalls` | Tool calls | 工具调用 |
| `details.subtoolCalls` | Subtool calls | 子工具调用 |
| `details.error` | Error | 错误 |
| `details.lastAttemptError` | Last attempt error | 上次尝试错误 |
| `details.failure.auth` | API key is invalid | API 密钥无效 |
| `details.retry` | Retry | 重试 |
| `details.retryDelay` | Retry delay | 重试延迟 |
| `details.result` | Result | 结果 |
| `details.compacted` | Compacted | 已压缩 |
| `details.assistantMessage` | Assistant Message | 助手消息 |
| `details.source` | Source | 来源 |
| `details.hierarchy` | Hierarchy | 层级 |
| `details.toolCall` | Tool Call | 工具调用 |
| `timeline.aria` | Trajectory timeline | 轨迹时间线 |
| `timeline.overviewAria` | Timeline overview; drag horizontally to focus events | 时间线概览；水平拖动可聚焦事件 |
| `timeline.noTimingData` | No timing data | 无计时数据 |
| `timeline.total` | Total {duration} | 总计 {duration} |
| `timeline.started` | Started {time} | 开始于 {time} |
| `timeline.ttftDecoding` | TTFT {ttft} · Decoding {decoding} | 首 token {ttft} · 解码 {decoding} |
| `layout.compacting` | Compacting context… | 正在压缩上下文… |
| `layout.compactionFailed` | Compaction failed | 上下文压缩失败 |
| `layout.compacted` | Context compacted | 上下文已压缩 |
| `layout.toolCallOnly` | Tool call only | 仅工具调用 |
| `attachment.list` | Attachments | 附件 |
| `attachment.imageName` | Image {index} | 图片 {index} |
| `layout.imageCount` | Images ×{count} | 图片 ×{count} |
| `layout.fileAttachments` | Files ×{count} | 文件 ×{count} |
| `layout.initialSystemPrompt` | Initial System Prompt | 初始系统提示词 |
| `layout.systemPromptUpdated` | System Prompt Updated | 系统提示词已更新 |
| `layout.toolsUpdated` | Tools Updated | 工具已更新 |
| `layout.toolAdded` | Tool added: {name} | 已添加工具：{name} |
| `layout.toolRemoved` | Tool removed: {name} | 已移除工具：{name} |
| `layout.toolUpdateNotice` | Tools updated | 工具已更新 |
| `layout.toolsAdded` | Added: {names} | 新增：{names} |
| `layout.toolsAddedCount` | {count} added | 新增 {count} 个 |
| `layout.toolsChanged` | {added} added, {removed} removed | 新增 {added} 个，移除 {removed} 个 |
| `layout.toolsRemoved` | Removed: {names} | 移除：{names} |
| `layout.toolsRemovedCount` | {count} removed | 移除 {count} 个 |
| `layout.systemPromptAndToolsUpdated` | System Prompt and Tools Updated | 系统提示词和工具已更新 |
| `layout.compactionInterrupted` | Compaction was interrupted before completion. | 上下文压缩在完成前被中断。 |

## ui-user-questions (`packages/client/ui-user-questions/src/client/locales.ts`, 31 keys)

| Key | en | zh |
|---|---|---|
| `error.incomplete` | Please complete this question first. | 请先完成这道问题。 |
| `error.unanswered` | Please select an option or enter a custom answer. | 请选择一个选项或填写自定义答案。 |
| `error.unavailable` | Cannot submit right now; try again in a moment. | 当前无法提交，请稍候再试。 |
| `error.resubmit` | The answer did not arrive before work continued; submit it again. | 回答未送达，工作已继续，请再提交一次。 |
| `status.sent` | Reply sent; the panel could not close. | 回答已发送；面板未能关闭。 |
| `wait.takeTime` | Take time | 慢慢回答 |
| `wait.countdown` | Continuing in {seconds}s | {seconds} 秒后继续工作 |
| `wait.paused` | Paused · {seconds}s remaining | 已暂停 · 剩余 {seconds} 秒 |
| `wait.held` | Waiting until you answer | 会一直等你回答 |
| `wait.continued` | Work continued — you can still answer | 已继续工作，仍可回答 |
| `review.status` | Answered | 已回答 |
| `review.skipped` | This question was skipped. | 这道问题当时被跳过。 |
| `reply.label` | Questions and answers | 问题与回答 |
| `reply.answerLabel` | Answer:  | 回答： |
| `reply.skipped` | Skipped | 已跳过 |
| `nav.prev` | Previous question | 上一题 |
| `nav.next` | Next question | 下一题 |
| `nav.minimize` | Collapse the question card | 收起问题卡片 |
| `nav.maximize` | Expand the question card | 展开问题卡片 |
| `nav.cancel` | Dismiss all questions | 放弃整组问题 |
| `nav.close` | Close the panel — reopen it from the tool call | 收起问题面板，可从工具调用重新打开 |
| `text.expand` | Expand | 展开 |
| `text.collapse` | Collapse | 收起 |
| `option.recommended` | Recommended | 推荐 |
| `custom.placeholder` | Type your answer | 输入你的答案 |
| `action.skip` | Skip | 跳过 |
| `action.next` | Next | 下一题 |
| `plan.header` | Plan review | 计划待审 |
| `plan.approve` | Approve | 同意执行 |
| `plan.decline` | Refuse | 拒绝 |
| `plan.discuss` | Request changes | 要求修改 |

## ui-workflow-run (`packages/client/ui-workflow-run/src/client/locales.ts`, 18 keys)

| Key | en | zh |
|---|---|---|
| `run.title` | {name} | {name} |
| `run.members.one` | {count} member | {count} 个成员 |
| `run.members.other` | {count} members | {count} 个成员 |
| `run.empty` | No members started | 没有启动成员 |
| `phase.unassigned` | Unphased | 未分阶段 |
| `phase.empty` | Empty phase name | 空阶段名 |
| `statusCount.running` | Running {count} | 运行中 {count} |
| `statusCount.completed` | Completed {count} | 已完成 {count} |
| `statusCount.failed` | Failed {count} | 失败 {count} |
| `statusCount.cancelled` | Cancelled {count} | 已取消 {count} |
| `statusCount.interrupted` | Interrupted {count} | 已中断 {count} |
| `member.empty` | Empty member name | 空成员名 |
| `member.open` | Open {name} | 打开 {name} |
| `status.running` | Running | 运行中 |
| `status.completed` | Completed | 已完成 |
| `status.failed` | Failed | 失败 |
| `status.cancelled` | Cancelled | 已取消 |
| `status.interrupted` | Interrupted | 已中断 |

## ui-workspace (`packages/client/ui-workspace/src/client/locales.ts`, 130 keys)

| Key | en | zh |
|---|---|---|
| `defaultWorkspace.failed` | Unable to create default workspace. Use Choose workspace to select a folder. | 无法创建默认工作区，请通过“选择工作区”选择文件夹 |
| `draft.workspaceRequired` | Choose a workspace first. | 请先选择工作区 |
| `draft.initializationFailed` | Could not fill the draft. Please try again shortly. | 暂时无法填入草稿，请稍后重试 |
| `group.ungrouped` | Ungrouped | 未分组 |
| `session.new` | New Session | 新会话 |
| `session.untitled` | Untitled | 未命名 |
| `shortcut.noSession` | Select a session first | 请先选择一个会话 |
| `shortcut.closeDialog` | Close the open dialog first | 请先关闭打开的对话框 |
| `shortcut.closePanel` | Close the open panel to return to the session | 请先关闭打开的面板，返回会话 |
| `shortcut.archivedReading` | Archived sessions have no unread reminders | 已归档的会话没有未读提醒 |
| `shortcut.toggleRead` | Toggle read/unread | 切换已读/未读 |
| `shortcut.readingUnavailable` | Reading state is unavailable. Reload the page to reconnect. | 当前无法修改阅读状态，请刷新页面以重新连接 |
| `shortcut.noPicker` | Directory picker unavailable | 目录选择器不可用 |
| `shortcut.directoryBusy` | Selecting or adding a workspace | 正在选择或添加工作区 |
| `shortcut.noCompletedTurn` | This session has no completed turn | 当前会话没有已结束的轮次 |
| `shortcut.forkFailed` | Could not fork the session. Try again. | 无法分叉会话，请重试 |
| `section.workspaces` | Workspaces | 工作区 |
| `section.sessions` | Sessions | 会话 |
| `viewOptions.label` | View options | 视图选项 |
| `groupBy.label` | Group by | 分组方式 |
| `groupBy.workspace` | WorkSpace | 按工作区 |
| `groupBy.workspaceTree` | Workspace Tree | 按工作区树 |
| `groupBy.flat` | In one list | 单列表 |
| `orderBy.label` | Order by | 排序方式 |
| `orderBy.manual` | Manual | 手动排序 |
| `orderBy.updated` | Last updated | 最近更新 |
| `filterBy.label` | Filter sessions | 筛选会话 |
| `viewOptions.hideArchived` | Hide archived | 隐藏已归档 |
| `viewOptions.showArchived` | All conversations (show archived) | 全部对话（显示已归档） |
| `viewOptions.onlyArchived` | Archived only | 仅显示已归档 |
| `sessions.expand` | Show {n} more sessions | 展开其余 {n} 个会话 |
| `sessions.collapse` | Show less | 收起 |
| `empty.none` | No sessions yet | 暂无会话 |
| `empty.noneArchived` | No archived sessions yet | 暂无已归档会话 |
| `empty.viewOthers` | View other sessions | 查看其他会话 |
| `empty.noMatches` | No matches | 无匹配结果 |
| `workspace.add` | Add workspace | 添加工作区 |
| `search.sessions.aria` | Search sessions | 搜索会话 |
| `search.placeholder` | Search session names | 搜索会话名称 |
| `search.clear` | Clear search | 清除搜索 |
| `search.results.aria` | Search results | 搜索结果 |
| `search.pending` | Searching session history… | 正在搜索会话历史… |
| `search.noMatches` | No matching sessions | 无匹配会话 |
| `search.hasMore` | Showing the first {n} results. Narrow your search. | 仅显示前 {n} 条结果，请缩小搜索范围。 |
| `menu.addWorkspace` | Add workspace… | 添加工作区… |
| `picker.loading` | Loading workspaces… | 正在加载工作区… |
| `picker.search` | Search workspaces | 搜索工作区 |
| `picker.noResults` | No matching workspaces | 未找到匹配的工作区 |
| `conflict.named` | A workspace named “{name}” already exists. | 已存在名为“{name}”的工作区。 |
| `folderError.title` | Couldn’t open folder | 无法打开文件夹 |
| `folderError.retry` | Choose again | 重新选择 |
| `rename` | Rename | 重命名 |
| `rename.workspace.title` | Rename workspace | 重命名工作区 |
| `rename.session.title` | Rename session | 重命名会话 |
| `field.workspaceName` | Workspace name | 工作区名称 |
| `field.sessionName` | Session name | 会话名称 |
| `delete.workspace` | Delete workspace | 删除工作区 |
| `delete.desc` | This removes “{name}” from the workspace list. The folder and session logs will be kept. Its sessions will appear under Ungrouped. | 将把“{name}”从工作区列表中移除。文件夹与会话记录会保留，其会话将显示在“未分组”下。 |
| `delete.pending` | Deleting workspace… | 正在删除工作区… |
| `menu.fork` | Fork session | 分叉会话 |
| `menu.archiveSession` | Archive session | 归档会话 |
| `menu.unarchiveSession` | Unarchive session | 取消归档 |
| `menu.pinSession` | Pin session | 置顶会话 |
| `menu.unpinSession` | Unpin session | 取消置顶 |
| `menu.sessionId` | Copy Session ID | 复制 Session ID |
| `toast.sessionIdCopied` | Session ID copied | Session ID 已复制 |
| `toast.sessionIdCopyFailed` | Copy failed. Try again. | 复制失败，请重试 |
| `row.archived` | Archived | 已归档 |
| `row.pinned` | Pinned | 已置顶 |
| `toast.archivedNotOpenable` | Archived sessions cannot be opened. Unarchive it to view. | 已归档对话暂时无法查看，请取消归档后查看 |
| `toast.archived` | Session archived. You can  | 会话已归档，可 |
| `toast.stoppedAndArchived` | Session stopped and archived. You can  | 已停止并归档，可 |
| `archive.confirm.title` | Stop and archive this session? | 停止并归档此会话？ |
| `archive.confirm.desc` | “{title}” still has work in progress. Archiving stops it first; you can restore the session later from the “All conversations (show archived)” filter in the sidebar, and the stopped work will not resume on its own. | “{title}”仍有正在进行的工作。归档会先停止这些工作；之后可在侧栏筛选“全部对话（显示已归档）”中恢复会话，被停止的工作不会自动继续。 |
| `archive.confirm.activity` | Work that will be stopped | 将被停止的工作 |
| `archive.confirm.turn` | The turn in progress | 进行中的回合 |
| `archive.confirm.subagents.one` | {n} running subagent: {names} | {n} 个运行中的子智能体：{names} |
| `archive.confirm.subagents.other` | {n} running subagents: {names} | {n} 个运行中的子智能体：{names} |
| `archive.confirm.jobs.one` | {n} background job: {names} | {n} 个后台任务：{names} |
| `archive.confirm.jobs.other` | {n} background jobs: {names} | {n} 个后台任务：{names} |
| `archive.confirm.schedules.one` | {n} scheduled reminder: {names} | {n} 条定时提醒：{names} |
| `archive.confirm.schedules.other` | {n} scheduled reminders: {names} | {n} 条定时提醒：{names} |
| `archive.confirm.other.one` | {n} other item of work ({kind}) | {n} 项其他工作（{kind}） |
| `archive.confirm.other.other` | {n} other items of work ({kind}) | {n} 项其他工作（{kind}） |
| `archive.confirm.listSeparator` | ,  | 、 |
| `archive.confirm.action` | Stop and archive | 停止并归档 |
| `archive.confirm.pending` | Stopping and archiving… | 正在停止并归档… |
| `toast.archivedUndo` | undo | 撤销 |
| `toast.archivedOr` |  or  | 或 |
| `toast.archivedFilter` | filter archived sessions | 筛选已归档会话 |
| `toast.pinFailed` | Pin failed. Try again later. | 置顶失败，请稍后重试 |
| `toast.unpinFailed` | Unpin failed. Try again later. | 取消置顶失败，请稍后重试 |
| `toast.createFailed` | New session failed: {message} | 新建会话失败：{message} |
| `toast.forkRequiresOpen` | Open the original session to complete migration before creating a branch. | 请先打开原会话完成迁移，再创建分支 |
| `toast.openForkSource` | Open original session | 打开原会话 |
| `sessions.count.one` | {n} session | {n} 个会话 |
| `sessions.count.other` | {n} sessions | {n} 个会话 |
| `actions.workspace.aria` | Workspace actions for {name} | 工作区“{name}”的操作 |
| `actions.session.aria` | Session actions for {name} | 会话“{name}”的操作 |
| `actions.archive` | Archive | 归档会话 |
| `actions.unarchive` | Unarchive | 取消归档 |
| `actions.pin` | Pin | 置顶会话 |
| `actions.unpin` | Unpin | 取消置顶 |
| `actions.newSession` | New session | 新会话 |
| `actions.newSession.aria` | New session in {name} | 在“{name}”中新建会话 |
| `status.running` | Running | 进行中 |
| `status.subagentsRunning.one` | {n} subagent running | {n} 个子智能体运行中 |
| `status.subagentsRunning.other` | {n} subagents running | {n} 个子智能体运行中 |
| `status.idle` | Idle | 空闲 |
| `status.waitingApproval` | Waiting for approval | 等待审批 |
| `status.planReview` | Plan awaiting review | 计划待审 |
| `status.waitingAnswer` | Waiting for answer | 等待回答 |
| `status.compact.approval` | Approval | 待审批 |
| `status.compact.planReview` | Plan review | 计划待审 |
| `status.compact.answer` | Answer | 待回答 |
| `status.unread` | Unread | 未读 |
| `status.failed` | Run failed | 运行出错 |
| `menu.markRead` | Mark as read | 标为已读 |
| `menu.markUnread` | Mark as unread | 标为未读 |
| `toast.readingFailed` | Could not confirm reading state. Try again. | 未能确认阅读状态，请重试 |
| `hover.created` | Created {time} | 创建于 {time} |
| `hover.copied` | Copied | 已复制 |
| `date.ymd` | {y}-{m}-{d} | {y}年{m}月{d}日 |
| `time.now` | now | 刚刚 |
| `time.minutes` | {n}min | {n}分钟 |
| `time.hours` | {n}h | {n}小时 |
| `time.days` | {n}d | {n}天 |
| `time.months` | {n}mo | {n}个月 |
| `time.years` | {n}y | {n}年 |
| `time.ago` | {t} ago | {t}前 |
