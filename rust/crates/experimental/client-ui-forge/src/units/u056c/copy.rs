//! Forge panel copy (`forgePanel` locale namespace) for the review page units,
//! mechanically transcribed from `packages/experimental/client-ui-forge/src/client/locales.ts`.
//!
//! Interpolation uses `{name}` placeholders exactly as the TypeScript `t`
//! function does; [`format_copy`] substitutes them. Ownership note: the full
//! locale namespace is shared with other units of this crate; this table is
//! the complete dictionary so every review surface reads identical copy.

use dsh_ui_prelude::Locale;

/// Locale namespace of the forge panel.
pub const NS: &str = "forgePanel";

fn zh(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "此文件另有 {count} 条注解未显示",
        "annotation.outdated" => "写在较早改动上的注解 · {count}",
        "branch.behind" => "落后于 {base}",
        "branch.changed" => "提交已更新，请重新检查后再打开更新菜单",
        "branch.confirm" => "确认更新",
        "branch.linked" => "工作树：{path}",
        "branch.method.merge" => "合并更新",
        "branch.method.rebase" => "变基更新",
        "branch.missing" => "工作树不可用：{path}",
        "branch.note.merge" => "在分支上新增一个合并提交",
        "branch.note.rebase" => "把分支上的提交逐个变基到 {base}，会改写这些提交",
        "branch.project" => "项目目录：{path}",
        "branch.update" => "更新分支",
        "branch.updateTitle" => "用 {base} 的新提交更新 {head}",
        "branch.worktree" => "工作树（基于 {base}）：{path}",
        "branchName.at" => "分支名不能是“@”",
        "branchName.at-brace" => "分支名不能包含“@{”",
        "branchName.character" => "分支名不能包含 ~ ^ : ? * [ \\ 这些字符",
        "branchName.dot-segment" => "“/”分隔的每一段都不能以“.”开头",
        "branchName.double-dot" => "分支名不能包含“..”",
        "branchName.double-slash" => "分支名不能包含连续的“/”",
        "branchName.empty" => "输入分支名称",
        "branchName.exists" => "分支 {name} 已存在",
        "branchName.invalid" => "Git 不接受这个分支名",
        "branchName.leading-dash" => "分支名不能以“-”开头",
        "branchName.leading-slash" => "分支名不能以“/”开头",
        "branchName.lock-segment" => "“/”分隔的每一段都不能以“.lock”结尾",
        "branchName.space" => "分支名不能包含空格",
        "branchName.trailing-dot" => "分支名不能以“.”结尾",
        "branchName.trailing-slash" => "分支名不能以“/”结尾",
        "change.actions" => "{name} 的操作",
        "change.check.queued" => "排队中",
        "change.check.running" => "进行中",
        "change.checks.cancelled" => "{count} 项已取消",
        "change.checks.failed" => "{count} 项失败",
        "change.checks.loadFailed" => "更多检查加载失败：{message}",
        "change.checks.loading" => "正在加载更多检查",
        "change.checks.other" => "其他 {count} 项",
        "change.checks.passed" => "{count} 项通过",
        "change.checks.retry" => "重试加载检查",
        "change.checks.running" => "{count} 项进行中",
        "change.checks.truncated" => "已加载 {count} 项检查，仍有更多",
        "change.ci.cancelled" => "已取消 {count} 项检查",
        "change.ci.failed" => "{count} 项检查失败",
        "change.ci.failedUnlisted" => "检查失败",
        "change.ci.none" => "没有检查",
        "change.ci.passed" => "检查通过",
        "change.ci.running" => "检查中",
        "change.collapse" => "收起 {name}",
        "change.copy" => "复制变更请求链接",
        "change.expand" => "展开 {name}",
        "change.failure.notFound" => "变更请求不存在或没有访问权限",
        "change.failure.rateLimited" => "代码托管平台暂时限制了请求，稍后会自动重试",
        "change.failure.unauthenticated" => "登录后才能读取状态",
        "change.failure.unavailable" => "无法读取变更请求状态",
        "change.flag.changesRequested" => "要求修改",
        "change.flag.conflicting" => "有冲突",
        "change.flag.draft" => "草稿",
        "change.markReady" => "标记为可评审",
        "change.merge" => "合并",
        "change.merge.conflicting" => "与 {base} 有冲突",
        "change.merge.mergeable" => "无冲突",
        "change.merge.unknown" => "正在检查冲突",
        "change.mergeChanged" => "提交已更新，请重新检查后再打开合并菜单",
        "change.mergeConfirm" => "确认合并",
        "change.mergeMethod.merge" => "创建合并提交",
        "change.mergeMethod.rebase" => "变基合并",
        "change.mergeMethod.squash" => "压缩合并",
        "change.mergeNote.merge" => "保留全部提交，并新增一个合并提交",
        "change.mergeNote.rebase" => "把提交逐个变基到 {base}",
        "change.mergeNote.squash" => "把全部提交压缩成一个提交",
        "change.mergeTitle" => "将 {name} 合并到 {base}",
        "change.mergedTo" => "已合并到 {base}",
        "change.number" => "#{number}",
        "change.remove" => "从本会话移除",
        "change.review.approved" => "已批准",
        "change.review.changesRequested" => "要求修改",
        "change.review.none" => "尚未请求评审",
        "change.review.required" => "等待评审",
        "change.row.changes" => "变更",
        "change.row.checks" => "检查",
        "change.row.merge" => "合并",
        "change.row.review" => "评审",
        "change.state.blocked" => "需要处理",
        "change.state.closed" => "已关闭",
        "change.state.draft" => "草稿",
        "change.state.merged" => "已合并",
        "change.state.open" => "打开",
        "change.state.unknown" => "未知",
        "change.stateAria" => "变更请求状态：{state}",
        "change.threads" => "{count} 条未解决讨论",
        "change.unserved" => "暂不支持读取该平台的变更请求状态",
        "change.view" => "在浏览器中打开",
        "change.viewChanges" => "查看变更",
        "change.viewChangesAria" => "查看 {name} 的变更：新增 {added} 行，删除 {deleted} 行",
        "changes.local.actions" => "本地变更操作",
        "changes.local.create" => "创建变更请求",
        "changes.local.prompt" => "为本会话的变更创建变更请求",
        "changes.local.summary" => "本地变更 · {count} 个文件",
        "changes.local.title" => "本地变更",
        "changes.local.viewAria" => "本地变更 · {count} 个文件，新增 {added} 行，删除 {deleted} 行",
        "checkout.detached" => "未在分支上",
        "checkout.failed" => "无法读取 Git 信息",
        "checkout.none" => "当前目录不是 Git 仓库",
        "checkout.project" => "项目目录",
        "checkout.projectActions" => "项目目录操作",
        "checkout.restore" => "恢复",
        "checkout.worktree" => "工作树",
        "checkout.worktreeActions" => "工作树目录操作",
        "checkout.worktreeFrom" => "工作树 · 基于 {base}",
        "checks.allPassed" => "{count} 项检查全部通过",
        "checks.group.cancelled" => "已取消",
        "checks.group.failed" => "失败",
        "checks.group.other" => "跳过与其他",
        "checks.group.passed" => "通过",
        "checks.group.running" => "进行中",
        "checks.rerunFailed" => "重跑失败项",
        "checks.showQuiet" => "显示其余 {count} 项（通过、跳过）",
        "commits.all" => "全部提交",
        "commits.aria" => "查看的提交：{commits}",
        "commits.count" => "{count} 个提交",
        "commits.failed" => "无法读取提交",
        "commits.loading" => "正在读取提交…",
        "commits.missing" => "所选的提交已不在其中",
        "commits.notLinear" => "这些提交不在同一条提交链上",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "按住 Shift 选择连续多个提交",
        "commits.showAll" => "查看全部提交",
        "commits.truncatedNewest" => "只列出了最新的 {count} 个提交",
        "commits.truncatedOldest" => "只列出了最早的 {count} 个提交",
        "connection.detail" => "Git 与变更请求信息可能已过时",
        "connection.title" => "状态已停止更新",
        "creation.base" => "基于",
        "creation.branch" => "分支",
        "creation.cancel" => "取消",
        "creation.checkout" => "检出文件",
        "creation.details" => "更多详情",
        "creation.error" => "原因",
        "creation.failed" => "创建工作树失败",
        "creation.fetch" => "获取 {branch}",
        "creation.head" => "当前 HEAD",
        "creation.prepare" => "创建分支",
        "creation.rename" => "更改名称",
        "creation.retry" => "重试",
        "creation.skip" => "不使用工作树",
        "creation.stopped" => "已停止创建工作树",
        "creation.title" => "正在创建工作树",
        "creation.useFetched" => "使用上次获取的版本",
        "creation.waiting" => "消息会在工作树建好后发送",
        "diff.allFiles" => "全部 {count} 个文件",
        "diff.allFilesLoading" => "全部文件",
        "diff.badgeUncommitted" => "未提交",
        "diff.base.aria" => "基准分支：{base}",
        "diff.base.automatic" => "默认",
        "diff.base.empty" => "没有匹配的分支",
        "diff.base.loading" => "正在读取分支…",
        "diff.base.local" => "本地分支",
        "diff.base.note" => "与 HEAD 和所选分支的合并基准比较，包含未提交的修改",
        "diff.base.remote" => "远程分支",
        "diff.base.search" => "搜索分支",
        "diff.base.uncommitted" => "包含未提交的修改",
        "diff.base.worktree" => "工作树起点",
        "diff.baseMissing" => "找不到基准分支 {base}，它可能已被删除",
        "diff.baseUnrelated" => "{base} 与 HEAD 没有共同历史",
        "diff.binary" => "二进制文件，无法显示变更",
        "diff.binaryLabel" => "二进制",
        "diff.collapseAll" => "全部折叠",
        "diff.copyPath" => "复制路径",
        "diff.deletedFile" => "已删除",
        "diff.empty" => "没有变更",
        "diff.error" => "无法读取变更",
        "diff.expandAll" => "全部展开",
        "diff.expandDown" => "向下展开 {count} 行",
        "diff.expandUp" => "向上展开 {count} 行",
        "diff.fileTooLarge" => "文件太大，无法显示变更",
        "diff.fileTree" => "文件树",
        "diff.filterConfigFailed" => {
            "无法完整读取 Git 过滤器配置，尚未执行比较。请检查 Git 配置和读取上限后重试"
        }
        "diff.filterFiles" => "筛选文件…",
        "diff.hideFileTree" => "隐藏文件树",
        "diff.largeCollapsed" => "文件较大，{count} 行变更已收起",
        "diff.loading" => "正在读取变更…",
        "diff.moreActions" => "{name} 的更多操作",
        "diff.moreOptions" => "更多视图选项",
        "diff.moveFileTreeRight" => "将文件树移到右侧",
        "diff.newFile" => "新文件",
        "diff.noForkPoint" => "找不到本分支的分叉点，请选择基准分支或其他范围",
        "diff.noMatchingFiles" => "没有匹配的文件",
        "diff.nowrap" => "关闭自动换行",
        "diff.omitted" => "另有 {count} 个未跟踪的文件没有列出",
        "diff.openFileInBrowser" => "在浏览器中查看文件",
        "diff.openFileInSidebar" => "在侧边栏打开整个文件",
        "diff.refresh" => "刷新变更",
        "diff.renamed" => "由 {from} 重命名",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "调整文件树宽度",
        "diff.scope.branch" => "分支",
        "diff.scope.staged" => "已暂存",
        "diff.scope.uncommitted" => "未提交",
        "diff.scope.unstaged" => "未暂存",
        "diff.scopeNote.staged" => "暂存区与 HEAD 比较",
        "diff.scopeNote.uncommitted" => "与 HEAD 比较，包含未跟踪的文件",
        "diff.scopeNote.unstaged" => "与暂存区比较，包含未跟踪的文件",
        "diff.showFileTreeLeft" => "在左侧显示文件树",
        "diff.split" => "切换为左右对比",
        "diff.splitAria" => "左右对比",
        "diff.stale" => "本地有 {count} 个提交尚未推送，这里显示的是变更请求上的变更",
        "diff.tab" => "变更",
        "diff.tabNumbered" => "#{number} 的变更",
        "diff.tooLarge" => "变更太大，无法在这里显示",
        "diff.unchanged" => "{count} 行未变更",
        "diff.unchangedRest" => "其余未变更的行",
        "diff.unified" => "切换为单栏对比",
        "diff.useAutomaticBase" => "使用默认基准分支",
        "diff.viewInBrowser" => "在浏览器中查看",
        "diff.wrap" => "开启自动换行",
        "diff.wrapAria" => "自动换行",
        "duration.hours" => "{hours} 小时 {minutes} 分",
        "duration.minutes" => "{minutes} 分 {seconds} 秒",
        "duration.seconds" => "{seconds} 秒",
        "filterLens.aria" => "筛选透镜",
        "filterLens.chosenAria" => "筛选透镜：{lens}",
        "filterLens.clear" => "清除透镜",
        "filterLens.failed" => "透镜「{lens}」没有完成：{message}",
        "filterLens.folded" => "另有 {count} 处与「{lens}」无关的改动已折叠",
        "filterLens.heading" => "筛选透镜",
        "filterLens.interrupted" => "透镜「{lens}」的请求中断了",
        "filterLens.label" => "透镜",
        "filterLens.none" => "不使用透镜",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "透镜「{lens}」已移除",
        "filterLens.stale" => "变更已重新读取，刷新后再按「{lens}」筛选",
        "filterLens.unfold" => "展开",
        "fold.less" => "收起",
        "fold.more" => "显示其余 {count} 个",
        "fold.name" => "{label}（变更请求）",
        "header.attention" => "本会话的变更请求需要处理",
        "issues.aria" => "打开 issue {label}：{title}",
        "issues.label" => "关联 issue",
        "issues.more" => " 等",
        "issues.separator" => "、",
        "lens.all" => "全部",
        "lens.aria" => "分层透镜",
        "lens.empty" => "没有要显示的文件",
        "lens.implementation" => "实现",
        "lens.interface" => "接口",
        "lens.menuAria" => "分层透镜：{lens}",
        "lens.test" => "测试",
        "lens.testHidden" => "测试文件已隐藏",
        "list.more" => "还有 {count} 个变更请求",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "在自己的工作树中",
        "missing.kept" => "可以在原位置恢复分支 {branch} 的工作树。删除前未提交的修改无法恢复",
        "missing.leave" => "在项目目录继续",
        "missing.recreated" => {
            "分支 {branch} 也已删除。恢复时会从创建时的提交重建分支，之后的提交和未提交的修改无法恢复"
        }
        "missing.restore" => "恢复工作树",
        "missing.title" => "工作树不可用",
        "missing.unknown" => {
            "工作树恢复尚未完成，暂时无法确认分支 {branch} 的状态。请排除恢复错误后重试，或在项目目录继续"
        }
        "missing.waiting" => "恢复工作树或在项目目录继续后，消息会接着发送",
        "nameDialog.auto" => "改回自动命名",
        "nameDialog.cancel" => "取消",
        "nameDialog.close" => "关闭",
        "nameDialog.confirm" => "确定",
        "nameDialog.field" => "分支名称",
        "nameDialog.hint" => "发送第一条消息时基于 {branch} 新建此分支，工作树目录与分支同名",
        "nameDialog.hintHead" => "发送第一条消息时基于当前 HEAD 新建此分支，工作树目录与分支同名",
        "nameDialog.prefixOnly" => "在前缀后输入名称",
        "nameDialog.retry" => "重试",
        "nameDialog.retryTitle" => "更改分支名称",
        "nameDialog.title" => "命名新分支",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "查看原因",
        "restoration.prepare" => "准备工作树",
        "restoration.title" => "正在恢复工作树",
        "retry" => "重试",
        "review.addComment" => "添加评论",
        "review.addToInput" => "添加到输入框",
        "review.approve" => "批准",
        "review.browserDraft" => "浏览器草稿",
        "review.browserDrafts" => {
            "有 {count} 条评论草稿只保存在此浏览器中，不在 {forge} 的待提交评审里。请先将它们加入评审或删除"
        }
        "review.cancel" => "取消",
        "review.close" => "关闭",
        "review.comment" => "留下评论…",
        "review.commentOnly" => "评论",
        "review.confirmRetry" => "已核对，允许重新提交",
        "review.decisionsLimited" => "{forge} 只允许你在这个 {noun} 上发表评论，不能批准或请求更改",
        "review.discard" => "丢弃评审",
        "review.discardConfirm" => "丢弃待提交的评审及其中的 {count} 条评论？此操作无法撤销",
        "review.discarded" => "已丢弃评审",
        "review.discarding" => "丢弃中…",
        "review.done" => "完成",
        "review.drafts" => "待提交评论（{count}）",
        "review.edit" => "编辑",
        "review.failed" => "提交失败：{message}",
        "review.hostActions" => "{forge} 评论选项",
        "review.inputFailed" => "输入框暂时无法添加引用，请稍后重试",
        "review.loadFailed" => "无法读取评审草稿，请检查浏览器存储",
        "review.outdated" => "代码已更新",
        "review.pending" => "待提交",
        "review.publish" => "发布单条评论",
        "review.published" => "已发布到 {forge}",
        "review.publishing" => "发布中…",
        "review.queue" => "加入评审",
        "review.quoted" => "已添加到输入框",
        "review.range" => "评论 {range}",
        "review.recheck" => "在 {forge} 查看",
        "review.recordActions" => "评论 {range} 的操作",
        "review.recordRemoved" => "已移除",
        "review.remove" => "删除",
        "review.removeRecord" => "移除",
        "review.requestChanges" => "请求更改",
        "review.saveFailed" => "无法保存评审草稿，请检查浏览器存储后重试",
        "review.selectLine" => "选择第 {line} 行",
        "review.stale" => "{noun} 已有新提交，请刷新并重新选择评论行",
        "review.startReview" => "开始评审",
        "review.submit" => "提交评审",
        "review.submitted" => "已提交评审",
        "review.submitting" => "提交中…",
        "review.summary" => "评审总结…",
        "review.summaryRequired" => "请求更改时，请填写评审总结",
        "review.unknown" => "无法确认提交结果。请先在 {forge} 核对，避免重复发布",
        "review.unsupported" => "此代码托管服务不支持提交评审",
        "reviewPage.addToChat" => "添加到对话",
        "reviewPage.addToChatFailed" => "没能添加到对话",
        "reviewPage.addedToChat" => "已添加到对话",
        "reviewPage.back" => "返回列表",
        "reviewPage.chat.headline" => "评审 {name}",
        "reviewPage.chat.mismatch" => {
            "当前工作区不是 {repository} 的检出，Agent 读不到这个变更请求的代码。"
        }
        "reviewPage.chat.new" => "新对话",
        "reviewPage.chat.openMain" => "在主界面打开",
        "reviewPage.chat.prompt.checks" => "解释失败的检查",
        "reviewPage.chat.prompt.review" => "评审这个变更请求",
        "reviewPage.chat.prompt.test" => "检出并运行相关测试",
        "reviewPage.chat.reference" => "变更请求 {name}：{title}\\n{url}",
        "reviewPage.chat.stageFailed" => "没能把变更请求关联到对话",
        "reviewPage.chat.unavailable" => "对话不可用",
        "reviewPage.chat.workspaceFailed" => "没能打开这个工作区：{message}",
        "reviewPage.chatQuotes" => "{count} 条引用待发送",
        "reviewPage.copyTitle" => "复制标题",
        "reviewPage.countAria" => "{count} 个变更请求等你评审",
        "reviewPage.created" => "{time}创建",
        "reviewPage.description" => "描述",
        "reviewPage.descriptionEmpty" => "没有描述",
        "reviewPage.descriptionFailed" => "描述读取失败：{message}",
        "reviewPage.empty.search" => "没有匹配的变更请求",
        "reviewPage.empty.section" => "没有变更请求",
        "reviewPage.filter" => "筛选",
        "reviewPage.filter.allRepositories" => "全部仓库",
        "reviewPage.filter.back" => "返回",
        "reviewPage.filter.compact" => "紧凑",
        "reviewPage.filter.detailed" => "详细",
        "reviewPage.filter.directOnly" => "只看直接请求我的",
        "reviewPage.filter.repository" => "仓库",
        "reviewPage.filter.requests" => "评审请求",
        "reviewPage.filter.teamRequests" => "包含团队请求",
        "reviewPage.filter.view" => "视图",
        "reviewPage.hideList" => "隐藏列表",
        "reviewPage.hint.approved" => "已批准",
        "reviewPage.hint.approvedByYou" => "你已批准",
        "reviewPage.hint.changesRequested" => "要求修改",
        "reviewPage.hint.rerequested" => "你请求过修改 · 已再次请求",
        "reviewPage.hint.team" => "团队 {team}",
        "reviewPage.issuesMore" => "等 {count} 个",
        "reviewPage.issuesMoreTruncated" => "等 {count}+ 个",
        "reviewPage.labelSeparator" => "、",
        "reviewPage.labelsAll" => "全部标签：{labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "读取 {host} 的列表失败：{message}",
        "reviewPage.loadFailed" => "变更请求读取失败",
        "reviewPage.loading" => "正在读取列表",
        "reviewPage.markdown.code" => "代码",
        "reviewPage.markdown.copied" => "已复制",
        "reviewPage.markdown.copy" => "复制",
        "reviewPage.markdown.footnotes" => "脚注",
        "reviewPage.markdown.unwrap" => "取消换行",
        "reviewPage.markdown.wrap" => "自动换行",
        "reviewPage.more" => "更多操作",
        "reviewPage.noHosts" => "没有能列出变更请求的代码托管平台",
        "reviewPage.noHostsHint" => {
            "启用 GitHub 组件后，这里会列出请你评审、你创建和与你有关的变更请求。"
        }
        "reviewPage.notFound" => "变更请求不存在或没有访问权限",
        "reviewPage.openUrl" => "打开 {url}",
        "reviewPage.panel" => "代码评审",
        "reviewPage.quoteToChat" => "引用到对话",
        "reviewPage.refresh" => "刷新状态",
        "reviewPage.requestReview" => "请求评审",
        "reviewPage.search" => "搜索，或粘贴变更请求链接",
        "reviewPage.section.authored" => "我创建的",
        "reviewPage.section.involved" => "与我有关",
        "reviewPage.section.reviewRequested" => "待我评审",
        "reviewPage.select" => "选择一个变更请求",
        "reviewPage.selectHint" => "从左侧列表选择，或在搜索框粘贴变更请求链接。",
        "reviewPage.showAll" => "显示全部 {count} 项",
        "reviewPage.showList" => "显示列表",
        "reviewPage.signIn" => "登录 {host} 后才能列出你的变更请求",
        "reviewPage.status" => "状态",
        "reviewPage.streamFailed" => "列表连接已中断",
        "reviewPage.tab.changes" => "变更",
        "reviewPage.tab.chat" => "对话",
        "reviewPage.tab.summary" => "概要",
        "reviewPage.tabs" => "变更请求详情",
        "reviewPage.title" => "代码评审",
        "reviewPage.truncated" => "还有 {count} 个未列出",
        "reviewPage.unrecognized" => "DSH 不认识这个链接的主机",
        "reviewPage.unrecognizedHint" => "只有已启用的代码托管组件所服务的主机能在这里打开。",
        "reviewPage.updated" => "{time}更新",
        "reviewers.approved" => "已批准",
        "reviewers.bot" => "bot",
        "reviewers.changesRequested" => "要求修改",
        "reviewers.codeOwner" => "代码所有者",
        "reviewers.commented" => "已评论",
        "reviewers.dismissed" => "已被撤销",
        "reviewers.empty" => "没有匹配的成员",
        "reviewers.loadFailed" => "无法列出成员",
        "reviewers.loading" => "正在加载成员",
        "reviewers.none" => "还没有评审者",
        "reviewers.older" => "早于最新提交",
        "reviewers.pending" => "待评审",
        "reviewers.requestMore" => "请求其他人评审…",
        "reviewers.rerequestAria" => "重新请求 {login} 评审",
        "reviewers.search" => "搜索成员",
        "reviewers.suggested" => "建议",
        "reviewers.team" => "团队",
        "reviewers.truncated" => "评审者较多，完整列表请在浏览器中查看",
        "settings.readOnly" => "此部署以只读方式保存设置。",
        "settings.retainOnArchive.description" => {
            "开启后，归档会话时保留它创建的工作树；关闭时，干净且无人引用的工作树会被删除，分支和提交仍然保留。"
        }
        "settings.retainOnArchive.title" => "归档时不删除工作树",
        "settings.save" => "保存",
        "settings.saveFailed" => "此部署未接受这些值，已保留以便修改。",
        "settings.saving" => "保存中…",
        "settings.unavailable" => "工作树设置不可用。",
        "signin.copy" => "复制登录命令",
        "signin.copyShort" => "复制",
        "signin.title" => "需要登录 {host}",
        "signin.unavailable" => "无法读取 {host} 的变更请求",
        "stream.failed" => "无法加载变更请求面板",
        "tab.title" => "变更请求",
        "tests.hide" => "隐藏测试文件",
        "tests.hideHint" => "不显示测试、快照、本地化文件、锁文件和生成的文件",
        "thread.author" => "作者",
        "thread.back" => "返回变更",
        "thread.bot" => "bot",
        "thread.close" => "关闭讨论列表",
        "thread.codeBlock" => "代码块",
        "thread.collapse" => "收起",
        "thread.commentActions" => "{author} 的评论操作",
        "thread.copied" => "复制成功",
        "thread.copy" => "复制",
        "thread.deleteConfirm" => "删除这条评论？",
        "thread.deleteLast" => "删除这条评论？它是讨论中唯一的评论，讨论也会一并删除",
        "thread.deletedAuthor" => "已删除的账号",
        "thread.deleting" => "删除中…",
        "thread.editAria" => "编辑评论",
        "thread.elsewhereTag" => "不在所选提交中",
        "thread.empty" => "还没有评审讨论",
        "thread.expand" => "展开",
        "thread.fileLevel" => "文件级讨论",
        "thread.filter.all" => "全部",
        "thread.filter.resolved" => "已解决",
        "thread.filter.unresolved" => "未解决",
        "thread.filterAria" => "筛选讨论",
        "thread.footnotes" => "脚注",
        "thread.hideOriginal" => "收起当时的文件",
        "thread.inputFailed" => "输入框暂时无法添加这个讨论，请稍后重试",
        "thread.list" => "讨论",
        "thread.listAria" => "讨论列表，共 {count} 个",
        "thread.loadFailed" => "无法读取 {forge} 讨论：{message}",
        "thread.next" => "跳到下一条未解决的讨论",
        "thread.none" => "没有符合筛选条件的讨论",
        "thread.onCommit" => "在 {commit} 上",
        "thread.openAll" => "在 {forge} 中查看",
        "thread.openOnHost" => "在 {forge} 中查看",
        "thread.originalFailed" => "无法读取当时的文件：{message}",
        "thread.originalLoading" => "正在读取当时的文件…",
        "thread.originally" => "原在 {range}",
        "thread.outdatedSection" => "{count} 条讨论已过期：所在代码已被后续提交修改",
        "thread.outdatedTag" => "已过期",
        "thread.replies" => "{count} 条回复",
        "thread.reply" => "回复",
        "thread.replyActions" => "回复选项",
        "thread.replyPlaceholder" => "回复…",
        "thread.resolve" => "解决讨论",
        "thread.resolvedRow" => "已解决的讨论 · {author}",
        "thread.save" => "保存",
        "thread.saving" => "保存中…",
        "thread.treeCount" => "{count} 条未解决的讨论",
        "thread.truncated" => "讨论太多，只显示了前 {count} 个",
        "thread.unresolve" => "取消解决",
        "thread.unresolvedAria" => "{name} 有 {count} 条未解决的讨论，跳到下一条",
        "thread.unresolvedCount" => "{count} 条未解决",
        "thread.unwrap" => "取消自动换行",
        "thread.viewOriginal" => "查看当时的文件",
        "thread.wrap" => "自动换行",
        "thread.writeFailed" => "{forge} 未执行此操作：{message}",
        "thread.writeStale" => "{noun} 已有新提交。讨论会按新提交重新读取，请核对后重试",
        "thread.writeUnknown" => "无法确认 {forge} 是否已执行。正在重新读取讨论，请核对后再重试",
        "thread.writeUnsupported" => "此代码托管服务不支持在这里修改讨论",
        "time.days" => "{n} 天前",
        "time.finished" => "{state} · {time}",
        "time.hours" => "{n} 小时前",
        "time.minutes" => "{n} 分钟前",
        "time.months" => "{n} 个月前",
        "time.now" => "刚刚",
        "time.short.days" => "{n}天",
        "time.short.hours" => "{n}小时",
        "time.short.minutes" => "{n}分钟",
        "time.short.months" => "{n}个月",
        "time.short.now" => "刚刚",
        "time.short.years" => "{n}年",
        "time.years" => "{n} 年前",
        "toast.actionUnknown" => "未能确认对 {name} 的操作是否已生效，请在浏览器中查看后再重试",
        "toast.archiveCleanupFailed" => "已归档，工作树清理失败。分支已保留，请检查工作树。",
        "toast.archiveCleanupScheduled" => "已归档，工作树将被清理",
        "toast.branchUpdateFailed" => "无法更新分支：{message}",
        "toast.branchUpdateStale" => "{name} 已有新提交，请重新检查后再更新",
        "toast.branchUpdated" => "已开始更新 {name} 的分支",
        "toast.branchesFailed" => "无法读取分支",
        "toast.copied" => "已复制链接",
        "toast.copyFailed" => "复制失败",
        "toast.expandFailed" => "无法显示未变更的行：{message}",
        "toast.expandStale" => "文件在读取变更后又有修改，刷新后再展开",
        "toast.leaveFailed" => "无法切换到项目目录，请稍后重试",
        "toast.markReadyFailed" => "标记失败：{message}",
        "toast.markedReady" => "已将 {name} 标记为可评审",
        "toast.mergeFailed" => "合并失败：{message}",
        "toast.mergeStale" => "{name} 有新的提交，确认后再合并",
        "toast.merged" => "已合并 {name}",
        "toast.pathCopied" => "已复制路径",
        "toast.promptFailed" => "无法发送消息",
        "toast.prompted" => "已发送：{text}",
        "toast.refreshFailed" => "刷新失败",
        "toast.removeFailed" => "移除失败",
        "toast.removed" => "已从本会话移除 {name}",
        "toast.rerunFailed" => "无法重跑检查：{message}",
        "toast.rerunRequested" => "已请求重跑 {name} 的检查",
        "toast.rerunStale" => "{name} 已有新提交，请查看新提交的检查后再重跑",
        "toast.restoreFailed" => "无法恢复工作树：{message}",
        "toast.restored" => "工作树已恢复",
        "toast.reviewRequestFailed" => "无法请求评审：{message}",
        "toast.reviewRequested" => "已请求 {login} 评审 {name}",
        "toast.undo" => "撤销",
        "toast.undoFailed" => "撤销失败",
        "toast.worktreeFailed" => "无法更改工作树选项",
        "toast.worktreeStarted" => "会话已开始，无法再改用工作树",
        "viewed.aria" => "将 {name} 标记为已审阅",
        "viewed.changed" => "有新改动",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "其中的文件都已审阅",
        "viewed.hint" => "按 V 切换当前文件",
        "viewed.hintHost" => "保存在 {forge} · 按 V 切换当前文件",
        "viewed.label" => "已审阅",
        "viewed.progress" => "已审阅 {viewed} / {total}",
        "viewed.progressAria" => "已审阅的文件",
        "viewed.readFailed" => "未能读取 {forge} 上的已审阅状态，暂时不能标记文件：{message}",
        "viewed.saveFailed" => "无法保存已审阅状态",
        "viewed.saving" => "正在保存到 {forge}…",
        "viewed.syncFailed" => "已审阅状态未能保存到 {forge}：{message}",
        "viewed.syncStale" => "{noun} 已有新提交，已审阅状态未保存。请刷新后再标记",
        "viewed.syncUnknown" => "未能确认已审阅状态是否已保存：{message}。刷新后可查看实际状态",
        "viewed.unavailable" => "未能读取 {forge} 上的已审阅状态",
        "worktree.base" => "基于 {branch}",
        "worktree.baseHead" => "基于当前 HEAD",
        "worktree.blocked.outside-writable-root" => {
            "这个工作区的 Git 数据不在可写目录中（例如工作区本身就是工作树），暂不支持使用工作树"
        }
        "worktree.blocked.read-only" => "只读模式下无法使用工作树",
        "worktree.currentBranch" => "当前分支",
        "worktree.currentBranchTip" => "当前分支：{branch}",
        "worktree.detachedTip" => "未在分支上 · {commit}",
        "worktree.hint" => {
            "在独立的工作树中运行本会话：发送后基于所选分支新建分支，修改和提交不影响项目目录"
        }
        "worktree.label" => "新建工作树",
        "worktree.name.add" => "指定新分支名称…",
        "worktree.name.auto" => "自动命名",
        "worktree.name.label" => "新分支名称",
        "worktree.namedTip" => "新分支 {name}，基于 {branch}",
        "worktree.namedTipHead" => "新分支 {name}，基于当前 HEAD",
        "worktree.pinned" => "当前分支与远程默认分支",
        "worktree.remoteDefault" => "远程默认",
        "worktree.remoteGroup" => "远程 · {remote}",
        _ => return None,
    })
}

fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "{count} more annotations in this file are not shown",
        "annotation.outdated" => "Annotations on an earlier change · {count}",
        "branch.behind" => "Behind {base}",
        "branch.changed" => "New commits arrived. Review them, then open this menu again.",
        "branch.confirm" => "Confirm update",
        "branch.linked" => "Worktree: {path}",
        "branch.method.merge" => "Update with merge commit",
        "branch.method.rebase" => "Update with rebase",
        "branch.missing" => "Worktree unavailable: {path}",
        "branch.note.merge" => "Adds a merge commit to the branch",
        "branch.note.rebase" => "Rebases the branch's commits onto {base}, rewriting them",
        "branch.project" => "Project directory: {path}",
        "branch.update" => "Update branch",
        "branch.updateTitle" => "Update {head} with new commits from {base}",
        "branch.worktree" => "Worktree (from {base}): {path}",
        "branchName.at" => "A branch cannot be named “@”",
        "branchName.at-brace" => "Branch names cannot contain “@{”",
        "branchName.character" => "Branch names cannot contain ~ ^ : ? * [ or \\",
        "branchName.dot-segment" => "No part between slashes can start with “.”",
        "branchName.double-dot" => "Branch names cannot contain “..”",
        "branchName.double-slash" => "Branch names cannot contain “//”",
        "branchName.empty" => "Enter a branch name",
        "branchName.exists" => "A branch named {name} already exists",
        "branchName.invalid" => "Git does not accept this branch name",
        "branchName.leading-dash" => "Branch names cannot start with “-”",
        "branchName.leading-slash" => "Branch names cannot start with “/”",
        "branchName.lock-segment" => "No part between slashes can end with “.lock”",
        "branchName.space" => "Branch names cannot contain spaces",
        "branchName.trailing-dot" => "Branch names cannot end with “.”",
        "branchName.trailing-slash" => "Branch names cannot end with “/”",
        "change.actions" => "Actions for {name}",
        "change.check.queued" => "Queued",
        "change.check.running" => "Running",
        "change.checks.cancelled" => "{count} cancelled",
        "change.checks.failed" => "{count} failed",
        "change.checks.loadFailed" => "Could not load more checks: {message}",
        "change.checks.loading" => "Loading more checks",
        "change.checks.other" => "{count} other",
        "change.checks.passed" => "{count} passed",
        "change.checks.retry" => "Retry loading checks",
        "change.checks.running" => "{count} running",
        "change.checks.truncated" => "{count} checks loaded; more available",
        "change.ci.cancelled" => "{count} checks cancelled",
        "change.ci.failed" => "{count} checks failed",
        "change.ci.failedUnlisted" => "Checks failed",
        "change.ci.none" => "No checks",
        "change.ci.passed" => "Checks passed",
        "change.ci.running" => "Checks running",
        "change.collapse" => "Collapse {name}",
        "change.copy" => "Copy change request link",
        "change.expand" => "Expand {name}",
        "change.failure.notFound" => "The change request does not exist or is not accessible",
        "change.failure.rateLimited" => "The code host is limiting requests; reading again shortly",
        "change.failure.unauthenticated" => "Sign in to read its status",
        "change.failure.unavailable" => "The change request status could not be read",
        "change.flag.changesRequested" => "Changes requested",
        "change.flag.conflicting" => "Conflicts",
        "change.flag.draft" => "Draft",
        "change.markReady" => "Ready for review",
        "change.merge" => "Merge",
        "change.merge.conflicting" => "Conflicts with {base}",
        "change.merge.mergeable" => "No conflicts",
        "change.merge.unknown" => "Checking for conflicts",
        "change.mergeChanged" => {
            "New commits arrived. Review them before reopening the merge menu."
        }
        "change.mergeConfirm" => "Confirm merge",
        "change.mergeMethod.merge" => "Create a merge commit",
        "change.mergeMethod.rebase" => "Rebase and merge",
        "change.mergeMethod.squash" => "Squash and merge",
        "change.mergeNote.merge" => "Keep every commit and add a merge commit",
        "change.mergeNote.rebase" => "Replay each commit onto {base}",
        "change.mergeNote.squash" => "Combine every commit into one",
        "change.mergeTitle" => "Merge {name} into {base}",
        "change.mergedTo" => "Merged into {base}",
        "change.number" => "#{number}",
        "change.remove" => "Remove from this Session",
        "change.review.approved" => "Approved",
        "change.review.changesRequested" => "Changes requested",
        "change.review.none" => "No review requested",
        "change.review.required" => "Review required",
        "change.row.changes" => "Changes",
        "change.row.checks" => "Checks",
        "change.row.merge" => "Merge",
        "change.row.review" => "Review",
        "change.state.blocked" => "Needs attention",
        "change.state.closed" => "Closed",
        "change.state.draft" => "Draft",
        "change.state.merged" => "Merged",
        "change.state.open" => "Open",
        "change.state.unknown" => "Unknown",
        "change.stateAria" => "Change request state: {state}",
        "change.threads" => "{count} unresolved threads",
        "change.unserved" => "Change request status is not supported for this code host yet",
        "change.view" => "Open in browser",
        "change.viewChanges" => "View changes",
        "change.viewChangesAria" => {
            "View the changes of {name}: {added} lines added, {deleted} lines deleted"
        }
        "changes.local.actions" => "Local changes actions",
        "changes.local.create" => "Create change request",
        "changes.local.prompt" => "Create a change request for the changes of this Session",
        "changes.local.summary" => "Local changes · {count} files",
        "changes.local.title" => "Local changes",
        "changes.local.viewAria" => {
            "Local changes · {count} files, {added} lines added, {deleted} lines deleted"
        }
        "checkout.detached" => "Not on a branch",
        "checkout.failed" => "Git information could not be read",
        "checkout.none" => "This directory is not a Git repository",
        "checkout.project" => "Project directory",
        "checkout.projectActions" => "Project directory actions",
        "checkout.restore" => "Restore",
        "checkout.worktree" => "Worktree",
        "checkout.worktreeActions" => "Worktree directory actions",
        "checkout.worktreeFrom" => "Worktree · from {base}",
        "checks.allPassed" => "All {count} checks passed",
        "checks.group.cancelled" => "Cancelled",
        "checks.group.failed" => "Failed",
        "checks.group.other" => "Skipped and other",
        "checks.group.passed" => "Passed",
        "checks.group.running" => "Running",
        "checks.rerunFailed" => "Rerun failed",
        "checks.showQuiet" => "Show {count} more (passed, skipped)",
        "commits.all" => "All commits",
        "commits.aria" => "Commits shown: {commits}",
        "commits.count" => "{count} commits",
        "commits.failed" => "Could not load commits",
        "commits.loading" => "Loading commits…",
        "commits.missing" => "The selected commits are no longer included",
        "commits.notLinear" => "These commits are not on one line of history",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Hold Shift to select consecutive commits",
        "commits.showAll" => "Show all commits",
        "commits.truncatedNewest" => "Only the latest {count} commits are listed",
        "commits.truncatedOldest" => "Only the earliest {count} commits are listed",
        "connection.detail" => "Git and change request details may be out of date",
        "connection.title" => "Status updates stopped",
        "creation.base" => "From",
        "creation.branch" => "Branch",
        "creation.cancel" => "Cancel",
        "creation.checkout" => "Check out files",
        "creation.details" => "More details",
        "creation.error" => "Reason",
        "creation.failed" => "The worktree could not be created",
        "creation.fetch" => "Fetch {branch}",
        "creation.head" => "Current HEAD",
        "creation.prepare" => "Create the branch",
        "creation.rename" => "Rename",
        "creation.retry" => "Retry",
        "creation.skip" => "Continue without a worktree",
        "creation.stopped" => "Worktree creation stopped",
        "creation.title" => "Creating the worktree",
        "creation.useFetched" => "Use the last fetched version",
        "creation.waiting" => "The message is sent once the worktree exists",
        "diff.allFiles" => "All {count} files",
        "diff.allFilesLoading" => "All files",
        "diff.badgeUncommitted" => "Uncommitted",
        "diff.base.aria" => "Base branch: {base}",
        "diff.base.automatic" => "Default",
        "diff.base.empty" => "No matching branches",
        "diff.base.loading" => "Reading branches…",
        "diff.base.local" => "Local branches",
        "diff.base.note" => {
            "Compared with the merge base of HEAD and the selected branch, including uncommitted changes"
        }
        "diff.base.remote" => "Remote branches",
        "diff.base.search" => "Search branches",
        "diff.base.uncommitted" => "Including uncommitted changes",
        "diff.base.worktree" => "Worktree start",
        "diff.baseMissing" => "The base branch {base} was not found; it may have been deleted",
        "diff.baseUnrelated" => "{base} shares no history with HEAD",
        "diff.binary" => "Binary file; its changes cannot be shown",
        "diff.binaryLabel" => "Binary",
        "diff.collapseAll" => "Collapse all files",
        "diff.copyPath" => "Copy path",
        "diff.deletedFile" => "Deleted",
        "diff.empty" => "No changes",
        "diff.error" => "The changes could not be read",
        "diff.expandAll" => "Expand all files",
        "diff.expandDown" => "Expand {count} lines down",
        "diff.expandUp" => "Expand {count} lines up",
        "diff.fileTooLarge" => "This file is too large to show",
        "diff.fileTree" => "File tree",
        "diff.filterConfigFailed" => {
            "No comparison was run because Git filter settings could not be read completely. Check the Git settings and output limit, then retry."
        }
        "diff.filterFiles" => "Filter files…",
        "diff.hideFileTree" => "Hide file tree",
        "diff.largeCollapsed" => "Large file: {count} changed lines collapsed",
        "diff.loading" => "Reading changes…",
        "diff.moreActions" => "More actions for {name}",
        "diff.moreOptions" => "More view options",
        "diff.moveFileTreeRight" => "Move file tree to the right",
        "diff.newFile" => "New file",
        "diff.noForkPoint" => {
            "No fork point was found for this branch; choose a base branch or another scope"
        }
        "diff.noMatchingFiles" => "No matching files",
        "diff.nowrap" => "Stop wrapping long lines",
        "diff.omitted" => "{count} more untracked files are not listed",
        "diff.openFileInBrowser" => "View file in browser",
        "diff.openFileInSidebar" => "Open the whole file in the sidebar",
        "diff.refresh" => "Refresh changes",
        "diff.renamed" => "Renamed from {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Resize file tree",
        "diff.scope.branch" => "Branch",
        "diff.scope.staged" => "Staged",
        "diff.scope.uncommitted" => "Uncommitted",
        "diff.scope.unstaged" => "Unstaged",
        "diff.scopeNote.staged" => "The index compared with HEAD",
        "diff.scopeNote.uncommitted" => "Compared with HEAD, including untracked files",
        "diff.scopeNote.unstaged" => "Compared with the index, including untracked files",
        "diff.showFileTreeLeft" => "Show file tree on the left",
        "diff.split" => "Show side by side",
        "diff.splitAria" => "Side by side",
        "diff.stale" => {
            "The local branch has {count} unpushed commits; these are the changes on the change request"
        }
        "diff.tab" => "Changes",
        "diff.tabNumbered" => "Changes in #{number}",
        "diff.tooLarge" => "These changes are too large to show here",
        "diff.unchanged" => "{count} unchanged lines",
        "diff.unchangedRest" => "Remaining unchanged lines",
        "diff.unified" => "Show in one column",
        "diff.useAutomaticBase" => "Use the default base branch",
        "diff.viewInBrowser" => "View in browser",
        "diff.wrap" => "Wrap long lines",
        "diff.wrapAria" => "Wrap lines",
        "duration.hours" => "{hours}h {minutes}m",
        "duration.minutes" => "{minutes}m {seconds}s",
        "duration.seconds" => "{seconds}s",
        "filterLens.aria" => "Filter lens",
        "filterLens.chosenAria" => "Filter lens: {lens}",
        "filterLens.clear" => "Clear lens",
        "filterLens.failed" => "The lens “{lens}” did not finish: {message}",
        "filterLens.folded" => "{count} changes unrelated to “{lens}” folded",
        "filterLens.heading" => "Filter lenses",
        "filterLens.interrupted" => "The lens “{lens}” stopped before it finished",
        "filterLens.label" => "Lens",
        "filterLens.none" => "No lens",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "The lens “{lens}” was removed",
        "filterLens.stale" => "The changes were read again; refresh to filter them by “{lens}”",
        "filterLens.unfold" => "Show",
        "fold.less" => "Show less",
        "fold.more" => "Show {count} more",
        "fold.name" => "{label} (change requests)",
        "header.attention" => "Change requests of this Session need attention",
        "issues.aria" => "Open issue {label}: {title}",
        "issues.label" => "Linked issues",
        "issues.more" => " and more",
        "issues.separator" => ", ",
        "lens.all" => "All",
        "lens.aria" => "Review layer",
        "lens.empty" => "No files to show",
        "lens.implementation" => "Implementation",
        "lens.interface" => "Interface",
        "lens.menuAria" => "Review layer: {lens}",
        "lens.test" => "Tests",
        "lens.testHidden" => "Test files are hidden",
        "list.more" => "{count} more change requests",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "In its own worktree",
        "missing.kept" => {
            "The worktree of branch {branch} can be restored at its original location. Uncommitted changes from before the removal cannot be recovered"
        }
        "missing.leave" => "Continue in the project",
        "missing.recreated" => {
            "Branch {branch} was removed too. Restoring creates it again at the commit the worktree started from, without later commits or uncommitted changes"
        }
        "missing.restore" => "Restore worktree",
        "missing.title" => "The worktree is unavailable",
        "missing.unknown" => {
            "Worktree restoration is incomplete and branch {branch} cannot be inspected. Resolve the restoration error and retry, or continue in the project."
        }
        "missing.waiting" => {
            "The message is sent after you restore the worktree or continue in the project"
        }
        "nameDialog.auto" => "Use a generated name",
        "nameDialog.cancel" => "Cancel",
        "nameDialog.close" => "Close",
        "nameDialog.confirm" => "Save",
        "nameDialog.field" => "Branch name",
        "nameDialog.hint" => {
            "The first message creates this branch from {branch}; the worktree directory takes its name"
        }
        "nameDialog.hintHead" => {
            "The first message creates this branch from the current HEAD; the worktree directory takes its name"
        }
        "nameDialog.prefixOnly" => "Type a name after the prefix",
        "nameDialog.retry" => "Retry",
        "nameDialog.retryTitle" => "Rename the branch",
        "nameDialog.title" => "Name the new branch",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Show the reason",
        "restoration.prepare" => "Prepare the worktree",
        "restoration.title" => "Restoring the worktree",
        "retry" => "Retry",
        "review.addComment" => "Add comment",
        "review.addToInput" => "Add to input",
        "review.approve" => "Approve",
        "review.browserDraft" => "Browser draft",
        "review.browserDrafts" => {
            "{count} comment drafts are saved only in this browser, not in your pending {forge} review. Add them to the review or delete them first."
        }
        "review.cancel" => "Cancel",
        "review.close" => "Close",
        "review.comment" => "Leave a comment…",
        "review.commentOnly" => "Comment",
        "review.confirmRetry" => "Checked; allow resubmission",
        "review.decisionsLimited" => {
            "{forge} lets you comment on this {noun}, but not approve it or request changes."
        }
        "review.discard" => "Discard review",
        "review.discardConfirm" => {
            "Discard your pending review and its {count} comments? This cannot be undone."
        }
        "review.discarded" => "Review discarded",
        "review.discarding" => "Discarding…",
        "review.done" => "Done",
        "review.drafts" => "Pending comments ({count})",
        "review.edit" => "Edit",
        "review.failed" => "Submission failed: {message}",
        "review.hostActions" => "{forge} comment options",
        "review.inputFailed" => "The input cannot accept a reference yet. Try again shortly.",
        "review.loadFailed" => "Could not read review drafts. Check browser storage.",
        "review.outdated" => "Code updated",
        "review.pending" => "Pending",
        "review.publish" => "Publish single comment",
        "review.published" => "Published to {forge}",
        "review.publishing" => "Publishing…",
        "review.queue" => "Add to review",
        "review.quoted" => "Added to input",
        "review.range" => "Comment on {range}",
        "review.recheck" => "View on {forge}",
        "review.recordActions" => "Actions for the comment on {range}",
        "review.recordRemoved" => "Removed",
        "review.remove" => "Delete",
        "review.removeRecord" => "Remove",
        "review.requestChanges" => "Request changes",
        "review.saveFailed" => {
            "Could not save the review draft. Check browser storage and try again."
        }
        "review.selectLine" => "Select line {line}",
        "review.stale" => "The {noun} has new commits. Refresh and select the comment lines again.",
        "review.startReview" => "Start review",
        "review.submit" => "Submit review",
        "review.submitted" => "Review submitted",
        "review.submitting" => "Submitting…",
        "review.summary" => "Review summary…",
        "review.summaryRequired" => "Enter a review summary to request changes.",
        "review.unknown" => {
            "The submission outcome is unknown. Check {forge} before publishing again."
        }
        "review.unsupported" => "This code host does not support review submission.",
        "reviewPage.addToChat" => "Add to chat",
        "reviewPage.addToChatFailed" => "Couldn't add to chat",
        "reviewPage.addedToChat" => "Added to chat",
        "reviewPage.back" => "Back to list",
        "reviewPage.chat.headline" => "Review {name}",
        "reviewPage.chat.mismatch" => {
            "The workspace is not a checkout of {repository}, so the Agent cannot read this change request's code."
        }
        "reviewPage.chat.new" => "New conversation",
        "reviewPage.chat.openMain" => "Open in main view",
        "reviewPage.chat.prompt.checks" => "Explain the failed checks",
        "reviewPage.chat.prompt.review" => "Review this change request",
        "reviewPage.chat.prompt.test" => "Check out and run the related tests",
        "reviewPage.chat.reference" => "Change request {name}: {title}\\n{url}",
        "reviewPage.chat.stageFailed" => "Couldn't link the change request to the conversation",
        "reviewPage.chat.unavailable" => "Conversation unavailable",
        "reviewPage.chat.workspaceFailed" => "Couldn't open this workspace: {message}",
        "reviewPage.chatQuotes" => "{count} quotes to send",
        "reviewPage.copyTitle" => "Copy title",
        "reviewPage.countAria" => "{count} change requests await your review",
        "reviewPage.created" => "Created {time}",
        "reviewPage.description" => "Description",
        "reviewPage.descriptionEmpty" => "No description",
        "reviewPage.descriptionFailed" => "Couldn't read the description: {message}",
        "reviewPage.empty.search" => "No matching change requests",
        "reviewPage.empty.section" => "No change requests",
        "reviewPage.filter" => "Filter",
        "reviewPage.filter.allRepositories" => "All repositories",
        "reviewPage.filter.back" => "Back",
        "reviewPage.filter.compact" => "Compact",
        "reviewPage.filter.detailed" => "Detailed",
        "reviewPage.filter.directOnly" => "Only requests made of me",
        "reviewPage.filter.repository" => "Repository",
        "reviewPage.filter.requests" => "Review requests",
        "reviewPage.filter.teamRequests" => "Include team requests",
        "reviewPage.filter.view" => "View",
        "reviewPage.hideList" => "Hide list",
        "reviewPage.hint.approved" => "Approved",
        "reviewPage.hint.approvedByYou" => "You approved",
        "reviewPage.hint.changesRequested" => "Changes requested",
        "reviewPage.hint.rerequested" => "You requested changes · Requested again",
        "reviewPage.hint.team" => "Team {team}",
        "reviewPage.issuesMore" => "and {count} more",
        "reviewPage.issuesMoreTruncated" => "and {count}+ more",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "All labels: {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "Couldn't read the list on {host}: {message}",
        "reviewPage.loadFailed" => "Couldn't read the change request",
        "reviewPage.loading" => "Reading the lists",
        "reviewPage.markdown.code" => "Code",
        "reviewPage.markdown.copied" => "Copied",
        "reviewPage.markdown.copy" => "Copy",
        "reviewPage.markdown.footnotes" => "Footnotes",
        "reviewPage.markdown.unwrap" => "Unwrap lines",
        "reviewPage.markdown.wrap" => "Wrap lines",
        "reviewPage.more" => "More actions",
        "reviewPage.noHosts" => "No code host lists change requests",
        "reviewPage.noHostsHint" => {
            "Enable the GitHub component to list the change requests that ask for your review, that you created, and that involve you."
        }
        "reviewPage.notFound" => "The change request does not exist or you cannot access it",
        "reviewPage.openUrl" => "Open {url}",
        "reviewPage.panel" => "Code review",
        "reviewPage.quoteToChat" => "Quote in chat",
        "reviewPage.refresh" => "Refresh status",
        "reviewPage.requestReview" => "Request a review",
        "reviewPage.search" => "Search, or paste a change request link",
        "reviewPage.section.authored" => "Created by me",
        "reviewPage.section.involved" => "Involving me",
        "reviewPage.section.reviewRequested" => "Review requested",
        "reviewPage.select" => "Select a change request",
        "reviewPage.selectHint" => {
            "Choose one from the list, or paste a change request link into the search box."
        }
        "reviewPage.showAll" => "Show all {count}",
        "reviewPage.showList" => "Show list",
        "reviewPage.signIn" => "Sign in to {host} to list your change requests",
        "reviewPage.status" => "Status",
        "reviewPage.streamFailed" => "The list connection ended",
        "reviewPage.tab.changes" => "Changes",
        "reviewPage.tab.chat" => "Chat",
        "reviewPage.tab.summary" => "Summary",
        "reviewPage.tabs" => "Change request details",
        "reviewPage.title" => "Code review",
        "reviewPage.truncated" => "{count} more not listed",
        "reviewPage.unrecognized" => "DSH does not recognize this link's host",
        "reviewPage.unrecognizedHint" => {
            "Only hosts that an enabled code host component serves open here."
        }
        "reviewPage.updated" => "Updated {time}",
        "reviewers.approved" => "Approved",
        "reviewers.bot" => "Bot",
        "reviewers.changesRequested" => "Changes requested",
        "reviewers.codeOwner" => "Code owner",
        "reviewers.commented" => "Commented",
        "reviewers.dismissed" => "Dismissed",
        "reviewers.empty" => "No matching people",
        "reviewers.loadFailed" => "Could not list people",
        "reviewers.loading" => "Loading people",
        "reviewers.none" => "No reviewers yet",
        "reviewers.older" => "Before the latest commit",
        "reviewers.pending" => "Awaiting review",
        "reviewers.requestMore" => "Request a review from someone else…",
        "reviewers.rerequestAria" => "Re-request a review from {login}",
        "reviewers.search" => "Search people",
        "reviewers.suggested" => "Suggested",
        "reviewers.team" => "Team",
        "reviewers.truncated" => {
            "Some reviewers are not listed; open the change request for all of them"
        }
        "settings.readOnly" => "This deployment stores settings read-only.",
        "settings.retainOnArchive.description" => {
            "When on, archiving a Session keeps the worktree it created; when off, a clean, unreferenced worktree is removed while its branch and commits remain."
        }
        "settings.retainOnArchive.title" => "Keep worktrees when archiving",
        "settings.save" => "Save",
        "settings.saveFailed" => {
            "The deployment did not accept these values; they were left for you to correct."
        }
        "settings.saving" => "Saving…",
        "settings.unavailable" => "Worktree settings are unavailable.",
        "signin.copy" => "Copy sign-in command",
        "signin.copyShort" => "Copy",
        "signin.title" => "Sign in to {host}",
        "signin.unavailable" => "Can't read change requests on {host}",
        "stream.failed" => "The change request panel could not load",
        "tab.title" => "Change requests",
        "tests.hide" => "Hide test files",
        "tests.hideHint" => "Hides tests, snapshots, locale files, lockfiles, and generated files",
        "thread.author" => "Author",
        "thread.back" => "Back to changes",
        "thread.bot" => "bot",
        "thread.close" => "Close the thread list",
        "thread.codeBlock" => "Code block",
        "thread.collapse" => "Collapse",
        "thread.commentActions" => "Actions for the comment by {author}",
        "thread.copied" => "Copied",
        "thread.copy" => "Copy",
        "thread.deleteConfirm" => "Delete this comment?",
        "thread.deleteLast" => {
            "Delete this comment? It is the only comment, so the thread is deleted too."
        }
        "thread.deletedAuthor" => "Deleted account",
        "thread.deleting" => "Deleting…",
        "thread.editAria" => "Edit comment",
        "thread.elsewhereTag" => "Not in the chosen commits",
        "thread.empty" => "No review threads yet",
        "thread.expand" => "Expand",
        "thread.fileLevel" => "File thread",
        "thread.filter.all" => "All",
        "thread.filter.resolved" => "Resolved",
        "thread.filter.unresolved" => "Unresolved",
        "thread.filterAria" => "Filter threads",
        "thread.footnotes" => "Footnotes",
        "thread.hideOriginal" => "Hide file at that commit",
        "thread.inputFailed" => "The input could not take this thread; try again later",
        "thread.list" => "Threads",
        "thread.listAria" => "Review threads, {count} in total",
        "thread.loadFailed" => "Could not read {forge} threads: {message}",
        "thread.next" => "Go to the next unresolved thread",
        "thread.none" => "No threads match this filter",
        "thread.onCommit" => "on {commit}",
        "thread.openAll" => "View on {forge}",
        "thread.openOnHost" => "View on {forge}",
        "thread.originalFailed" => "Could not read the file at that commit: {message}",
        "thread.originalLoading" => "Reading the file at that commit…",
        "thread.originally" => "Originally {range}",
        "thread.outdatedSection" => "{count} outdated threads: later commits changed their code",
        "thread.outdatedTag" => "Outdated",
        "thread.replies" => "{count} replies",
        "thread.reply" => "Reply",
        "thread.replyActions" => "Reply options",
        "thread.replyPlaceholder" => "Reply…",
        "thread.resolve" => "Resolve thread",
        "thread.resolvedRow" => "Resolved thread · {author}",
        "thread.save" => "Save",
        "thread.saving" => "Saving…",
        "thread.treeCount" => "{count} unresolved threads",
        "thread.truncated" => "Too many threads; showing the first {count}",
        "thread.unresolve" => "Unresolve thread",
        "thread.unresolvedAria" => "{name} has {count} unresolved threads; go to the next one",
        "thread.unresolvedCount" => "{count} unresolved",
        "thread.unwrap" => "Do not wrap lines",
        "thread.viewOriginal" => "View file at that commit",
        "thread.wrap" => "Wrap lines",
        "thread.writeFailed" => "{forge} did not apply this: {message}",
        "thread.writeStale" => {
            "The {noun} has new commits. The threads are read again at the new head; check them, then retry."
        }
        "thread.writeUnknown" => {
            "Could not confirm whether {forge} applied this. The threads are being read again; check them before retrying."
        }
        "thread.writeUnsupported" => "This code host does not support changing threads here.",
        "time.days" => "{n} d ago",
        "time.finished" => "{state} · {time}",
        "time.hours" => "{n} h ago",
        "time.minutes" => "{n} min ago",
        "time.months" => "{n} mo ago",
        "time.now" => "just now",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}min",
        "time.short.months" => "{n}mo",
        "time.short.now" => "now",
        "time.short.years" => "{n}y",
        "time.years" => "{n} y ago",
        "toast.actionUnknown" => {
            "Could not confirm whether the action on {name} took effect. Check it in the browser before trying again."
        }
        "toast.archiveCleanupFailed" => {
            "Archived; worktree cleanup failed. The branch is retained. Check the worktree."
        }
        "toast.archiveCleanupScheduled" => "Archived; the worktree will be cleaned up",
        "toast.branchUpdateFailed" => "Could not update the branch: {message}",
        "toast.branchUpdateStale" => "{name} has new commits. Review them before updating.",
        "toast.branchUpdated" => "Started updating the branch of {name}",
        "toast.branchesFailed" => "Branches could not be read",
        "toast.copied" => "Link copied",
        "toast.copyFailed" => "Copy failed",
        "toast.expandFailed" => "Unchanged lines could not be shown: {message}",
        "toast.expandStale" => {
            "The file changed after its changes were read; refresh before expanding"
        }
        "toast.leaveFailed" => "Could not switch to the project directory; try again",
        "toast.markReadyFailed" => "Could not mark it ready: {message}",
        "toast.markedReady" => "Marked {name} ready for review",
        "toast.mergeFailed" => "Could not merge: {message}",
        "toast.mergeStale" => "{name} has new commits; review them before merging",
        "toast.merged" => "Merged {name}",
        "toast.pathCopied" => "Path copied",
        "toast.promptFailed" => "The message could not be sent",
        "toast.prompted" => "Sent: {text}",
        "toast.refreshFailed" => "Refresh failed",
        "toast.removeFailed" => "Removal failed",
        "toast.removed" => "Removed {name} from this Session",
        "toast.rerunFailed" => "Could not rerun the checks: {message}",
        "toast.rerunRequested" => "Requested a rerun of the checks of {name}",
        "toast.rerunStale" => {
            "{name} has new commits. Check the new commit's checks before rerunning."
        }
        "toast.restoreFailed" => "The worktree could not be restored: {message}",
        "toast.restored" => "Worktree restored",
        "toast.reviewRequestFailed" => "Could not request the review: {message}",
        "toast.reviewRequested" => "Requested a review of {name} from {login}",
        "toast.undo" => "Undo",
        "toast.undoFailed" => "Undo failed",
        "toast.worktreeFailed" => "The worktree option could not change",
        "toast.worktreeStarted" => "This Session has started, so it can no longer use a worktree",
        "viewed.aria" => "Mark {name} as viewed",
        "viewed.changed" => "Changed since viewed",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Every file in it is viewed",
        "viewed.hint" => "Press V to toggle the current file",
        "viewed.hintHost" => "Saved on {forge} · Press V to toggle the current file",
        "viewed.label" => "Viewed",
        "viewed.progress" => "{viewed} / {total} viewed",
        "viewed.progressAria" => "Viewed files",
        "viewed.readFailed" => {
            "Could not read viewed files from {forge}, so files cannot be marked: {message}"
        }
        "viewed.saveFailed" => "Could not save the viewed state",
        "viewed.saving" => "Saving to {forge}…",
        "viewed.syncFailed" => "Could not save the viewed mark to {forge}: {message}",
        "viewed.syncStale" => {
            "The {noun} has new commits, so the viewed mark was not saved. Refresh and mark the file again."
        }
        "viewed.syncUnknown" => {
            "Could not confirm that the viewed mark was saved: {message}. Refresh to see where it stands."
        }
        "viewed.unavailable" => "Could not read viewed files from {forge}",
        "worktree.base" => "From {branch}",
        "worktree.baseHead" => "From the current HEAD",
        "worktree.blocked.outside-writable-root" => {
            "The Git data of this workspace is outside the writable directories, as when the workspace is itself a worktree, so it cannot use a worktree yet"
        }
        "worktree.blocked.read-only" => "A read-only Session cannot use a worktree",
        "worktree.currentBranch" => "Current",
        "worktree.currentBranchTip" => "Current branch: {branch}",
        "worktree.detachedTip" => "Not on a branch · {commit}",
        "worktree.hint" => {
            "Run this Session in its own worktree: sending creates a new branch from the chosen one, so changes and commits leave the project directory alone"
        }
        "worktree.label" => "New worktree",
        "worktree.name.add" => "Name the new branch…",
        "worktree.name.auto" => "Generated",
        "worktree.name.label" => "New branch name",
        "worktree.namedTip" => "New branch {name} from {branch}",
        "worktree.namedTipHead" => "New branch {name} from the current HEAD",
        "worktree.pinned" => "Current and remote default branches",
        "worktree.remoteDefault" => "Remote default",
        "worktree.remoteGroup" => "Remote · {remote}",
        _ => return None,
    })
}

fn ja(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "このファイルには表示されていない注釈がさらに {count} 件あります",
        "annotation.outdated" => "以前の変更への注釈 · {count}",
        "branch.behind" => "{base} より遅れています",
        "branch.changed" => {
            "コミットが更新されました。確認してからもう一度メニューを開いてください"
        }
        "branch.confirm" => "更新を確定",
        "branch.linked" => "ワークツリー：{path}",
        "branch.method.merge" => "マージコミットで更新",
        "branch.method.rebase" => "リベースで更新",
        "branch.missing" => "ワークツリー利用不可：{path}",
        "branch.note.merge" => "ブランチにマージコミットを追加します",
        "branch.note.rebase" => "ブランチのコミットを {base} にリベースし、コミットを書き換えます",
        "branch.project" => "プロジェクトディレクトリ：{path}",
        "branch.update" => "ブランチを更新",
        "branch.updateTitle" => "{base} の新しいコミットで {head} を更新",
        "branch.worktree" => "ワークツリー（基点 {base}）：{path}",
        "branchName.at" => "ブランチ名を「@」にすることはできません",
        "branchName.at-brace" => "ブランチ名に「@{」は使えません",
        "branchName.character" => "ブランチ名に ~ ^ : ? * [ \\ は使えません",
        "branchName.dot-segment" => "「/」で区切った各部分を「.」で始めることはできません",
        "branchName.double-dot" => "ブランチ名に「..」は使えません",
        "branchName.double-slash" => "ブランチ名に「//」は使えません",
        "branchName.empty" => "ブランチ名を入力してください",
        "branchName.exists" => "ブランチ {name} はすでに存在します",
        "branchName.invalid" => "Git がこのブランチ名を受け付けません",
        "branchName.leading-dash" => "ブランチ名を「-」で始めることはできません",
        "branchName.leading-slash" => "ブランチ名を「/」で始めることはできません",
        "branchName.lock-segment" => "「/」で区切った各部分を「.lock」で終えることはできません",
        "branchName.space" => "ブランチ名に空白は使えません",
        "branchName.trailing-dot" => "ブランチ名を「.」で終えることはできません",
        "branchName.trailing-slash" => "ブランチ名を「/」で終えることはできません",
        "change.actions" => "{name} の操作",
        "change.check.queued" => "キュー待ち",
        "change.check.running" => "実行中",
        "change.checks.cancelled" => "{count} 件キャンセル",
        "change.checks.failed" => "{count} 件失敗",
        "change.checks.loadFailed" => "追加のチェックを読み込めませんでした: {message}",
        "change.checks.loading" => "追加のチェックを読み込み中",
        "change.checks.other" => "その他 {count} 件",
        "change.checks.passed" => "{count} 件成功",
        "change.checks.retry" => "チェックの読み込みを再試行",
        "change.checks.running" => "{count} 件実行中",
        "change.checks.truncated" => "{count} 件のチェックを読み込み済み（続きあり）",
        "change.ci.cancelled" => "{count} 件のチェックがキャンセルされました",
        "change.ci.failed" => "{count} 件のチェックが失敗",
        "change.ci.failedUnlisted" => "チェック失敗",
        "change.ci.none" => "チェックなし",
        "change.ci.passed" => "チェック成功",
        "change.ci.running" => "チェック実行中",
        "change.collapse" => "{name} を折りたたむ",
        "change.copy" => "変更リクエストのリンクをコピー",
        "change.expand" => "{name} を展開",
        "change.failure.notFound" => "変更リクエストが存在しないか、アクセス権がありません",
        "change.failure.rateLimited" => {
            "コードホストがリクエストを制限しています。しばらくすると自動で再試行します"
        }
        "change.failure.unauthenticated" => "状態を読むにはログインしてください",
        "change.failure.unavailable" => "変更リクエストの状態を読み取れませんでした",
        "change.flag.changesRequested" => "変更が要求されています",
        "change.flag.conflicting" => "競合あり",
        "change.flag.draft" => "下書き",
        "change.markReady" => "レビュー可能にする",
        "change.merge" => "マージ",
        "change.merge.conflicting" => "{base} と競合",
        "change.merge.mergeable" => "競合なし",
        "change.merge.unknown" => "競合を確認中",
        "change.mergeChanged" => {
            "新しいコミットがあります。確認してからマージメニューを開き直してください"
        }
        "change.mergeConfirm" => "マージを確認",
        "change.mergeMethod.merge" => "マージコミットを作成",
        "change.mergeMethod.rebase" => "リベースしてマージ",
        "change.mergeMethod.squash" => "スカッシュしてマージ",
        "change.mergeNote.merge" => "すべてのコミットを保持し、マージコミットを追加",
        "change.mergeNote.rebase" => "各コミットを {base} 上にリベース",
        "change.mergeNote.squash" => "すべてのコミットを1つにまとめる",
        "change.mergeTitle" => "{name} を {base} にマージ",
        "change.mergedTo" => "{base} にマージ済み",
        "change.number" => "#{number}",
        "change.remove" => "このセッションから削除",
        "change.review.approved" => "承認済み",
        "change.review.changesRequested" => "変更が要求されています",
        "change.review.none" => "レビュー未依頼",
        "change.review.required" => "レビュー待ち",
        "change.row.changes" => "変更",
        "change.row.checks" => "チェック",
        "change.row.merge" => "マージ",
        "change.row.review" => "レビュー",
        "change.state.blocked" => "対応が必要",
        "change.state.closed" => "クローズ済み",
        "change.state.draft" => "下書き",
        "change.state.merged" => "マージ済み",
        "change.state.open" => "オープン",
        "change.state.unknown" => "不明",
        "change.stateAria" => "変更リクエストの状態：{state}",
        "change.threads" => "未解決のスレッド {count} 件",
        "change.unserved" => "このコードホストの変更リクエストの状態はまだサポートされていません",
        "change.view" => "ブラウザーで開く",
        "change.viewChanges" => "変更を表示",
        "change.viewChangesAria" => "{name} の変更を表示：{added} 行追加、{deleted} 行削除",
        "changes.local.actions" => "ローカル変更の操作",
        "changes.local.create" => "変更リクエストを作成",
        "changes.local.prompt" => "このセッションの変更について変更リクエストを作成してください",
        "changes.local.summary" => "ローカル変更 · {count} 個のファイル",
        "changes.local.title" => "ローカルの変更",
        "changes.local.viewAria" => {
            "ローカル変更 · {count} 個のファイル、{added} 行追加、{deleted} 行削除"
        }
        "checkout.detached" => "ブランチ上にありません",
        "checkout.failed" => "Git 情報を読み取れませんでした",
        "checkout.none" => "このディレクトリは Git リポジトリではありません",
        "checkout.project" => "プロジェクトディレクトリ",
        "checkout.projectActions" => "プロジェクトディレクトリの操作",
        "checkout.restore" => "復元",
        "checkout.worktree" => "ワークツリー",
        "checkout.worktreeActions" => "ワークツリーディレクトリの操作",
        "checkout.worktreeFrom" => "ワークツリー · 基点 {base}",
        "checks.allPassed" => "{count} 件のチェックがすべて成功",
        "checks.group.cancelled" => "キャンセル済み",
        "checks.group.failed" => "失敗",
        "checks.group.other" => "スキップとその他",
        "checks.group.passed" => "成功",
        "checks.group.running" => "実行中",
        "checks.rerunFailed" => "失敗分を再実行",
        "checks.showQuiet" => "残り {count} 件を表示（成功・スキップ）",
        "commits.all" => "すべてのコミット",
        "commits.aria" => "表示中のコミット：{commits}",
        "commits.count" => "{count} 件のコミット",
        "commits.failed" => "コミットを読み込めませんでした",
        "commits.loading" => "コミットを読み込み中…",
        "commits.missing" => "選択したコミットは含まれなくなりました",
        "commits.notLinear" => "これらのコミットは 1 本の履歴上にありません",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Shift を押しながら連続するコミットを選択",
        "commits.showAll" => "すべてのコミットを表示",
        "commits.truncatedNewest" => "最新の {count} 件のコミットのみ表示しています",
        "commits.truncatedOldest" => "最初の {count} 件のコミットのみ表示しています",
        "connection.detail" => "Git と変更リクエストの情報が古い可能性があります",
        "connection.title" => "ステータスの更新が停止しました",
        "creation.base" => "基点",
        "creation.branch" => "ブランチ",
        "creation.cancel" => "キャンセル",
        "creation.checkout" => "ファイルをチェックアウト",
        "creation.details" => "詳細",
        "creation.error" => "理由",
        "creation.failed" => "ワークツリーを作成できませんでした",
        "creation.fetch" => "{branch} を取得",
        "creation.head" => "現在の HEAD",
        "creation.prepare" => "ブランチを作成",
        "creation.rename" => "名前を変更",
        "creation.retry" => "再試行",
        "creation.skip" => "ワークツリーを使わずに続行",
        "creation.stopped" => "ワークツリーの作成を停止しました",
        "creation.title" => "ワークツリーを作成中",
        "creation.useFetched" => "前回取得したバージョンを使う",
        "creation.waiting" => "ワークツリーの作成後にメッセージを送信します",
        "diff.allFiles" => "全 {count} ファイル",
        "diff.allFilesLoading" => "すべてのファイル",
        "diff.badgeUncommitted" => "未コミット",
        "diff.base.aria" => "基準ブランチ：{base}",
        "diff.base.automatic" => "デフォルト",
        "diff.base.empty" => "一致するブランチがありません",
        "diff.base.loading" => "ブランチを読み取り中…",
        "diff.base.local" => "ローカルブランチ",
        "diff.base.note" => "HEAD と選択したブランチのマージベースと比較、未コミットの変更を含む",
        "diff.base.remote" => "リモートブランチ",
        "diff.base.search" => "ブランチを検索",
        "diff.base.uncommitted" => "未コミットの変更を含む",
        "diff.base.worktree" => "ワークツリーの起点",
        "diff.baseMissing" => "基準ブランチ {base} が見つかりません。削除された可能性があります",
        "diff.baseUnrelated" => "{base} は HEAD と共通の履歴がありません",
        "diff.binary" => "バイナリファイルのため変更を表示できません",
        "diff.binaryLabel" => "バイナリ",
        "diff.collapseAll" => "すべてのファイルを折りたたむ",
        "diff.copyPath" => "パスをコピー",
        "diff.deletedFile" => "削除済み",
        "diff.empty" => "変更なし",
        "diff.error" => "変更を読み取れませんでした",
        "diff.expandAll" => "すべてのファイルを展開",
        "diff.expandDown" => "下へ {count} 行展開",
        "diff.expandUp" => "上へ {count} 行展開",
        "diff.fileTooLarge" => "ファイルが大きすぎて表示できません",
        "diff.fileTree" => "ファイルツリー",
        "diff.filterConfigFailed" => {
            "Git フィルター設定を完全に読み取れないため、比較を実行していません。Git の設定と出力上限を確認して再試行してください。"
        }
        "diff.filterFiles" => "ファイルを絞り込み…",
        "diff.hideFileTree" => "ファイルツリーを非表示",
        "diff.largeCollapsed" => "大きなファイル：変更された {count} 行を折りたたみました",
        "diff.loading" => "変更を読み取り中…",
        "diff.moreActions" => "{name} のその他の操作",
        "diff.moreOptions" => "その他の表示オプション",
        "diff.moveFileTreeRight" => "ファイルツリーを右側に移動",
        "diff.newFile" => "新規ファイル",
        "diff.noForkPoint" => {
            "このブランチの分岐点が見つかりません。基準ブランチか別の範囲を選んでください"
        }
        "diff.noMatchingFiles" => "一致するファイルがありません",
        "diff.nowrap" => "長い行を折り返さない",
        "diff.omitted" => "ほかに {count} 個の未追跡ファイルがあります",
        "diff.openFileInBrowser" => "ブラウザーでファイルを表示",
        "diff.openFileInSidebar" => "サイドバーでファイル全体を開く",
        "diff.refresh" => "変更を更新",
        "diff.renamed" => "{from} から名前変更",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "ファイルツリーの幅を変更",
        "diff.scope.branch" => "ブランチ",
        "diff.scope.staged" => "ステージ済み",
        "diff.scope.uncommitted" => "未コミット",
        "diff.scope.unstaged" => "未ステージ",
        "diff.scopeNote.staged" => "インデックスと HEAD を比較",
        "diff.scopeNote.uncommitted" => "HEAD と比較、未追跡ファイルを含む",
        "diff.scopeNote.unstaged" => "インデックスと比較、未追跡ファイルを含む",
        "diff.showFileTreeLeft" => "ファイルツリーを左側に表示",
        "diff.split" => "左右に並べて表示",
        "diff.splitAria" => "左右表示",
        "diff.stale" => {
            "ローカルブランチに未プッシュのコミットが {count} 件あります。ここには変更リクエストの変更を表示しています"
        }
        "diff.tab" => "変更",
        "diff.tabNumbered" => "#{number} の変更",
        "diff.tooLarge" => "変更が大きすぎるため、ここには表示できません",
        "diff.unchanged" => "未変更 {count} 行",
        "diff.unchangedRest" => "残りの未変更行",
        "diff.unified" => "1列で表示",
        "diff.useAutomaticBase" => "デフォルトの基準ブランチを使う",
        "diff.viewInBrowser" => "ブラウザーで表示",
        "diff.wrap" => "長い行を折り返す",
        "diff.wrapAria" => "行を折り返す",
        "duration.hours" => "{hours}時間 {minutes}分",
        "duration.minutes" => "{minutes}分 {seconds}秒",
        "duration.seconds" => "{seconds}秒",
        "filterLens.aria" => "フィルターレンズ",
        "filterLens.chosenAria" => "フィルターレンズ: {lens}",
        "filterLens.clear" => "レンズを解除",
        "filterLens.failed" => "レンズ「{lens}」が完了しませんでした: {message}",
        "filterLens.folded" => "「{lens}」に関係しない {count} 件の変更を折りたたみました",
        "filterLens.heading" => "フィルターレンズ",
        "filterLens.interrupted" => "レンズ「{lens}」の要求が中断されました",
        "filterLens.label" => "レンズ",
        "filterLens.none" => "レンズなし",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "レンズ「{lens}」は削除されました",
        "filterLens.stale" => {
            "変更が再読み込みされました。更新してから「{lens}」で絞り込んでください"
        }
        "filterLens.unfold" => "表示",
        "fold.less" => "折りたたむ",
        "fold.more" => "残り{count}件を表示",
        "fold.name" => "{label}（変更リクエスト）",
        "header.attention" => "このセッションの変更リクエストに対応が必要です",
        "issues.aria" => "issue {label} を開く：{title}",
        "issues.label" => "関連 issue",
        "issues.more" => " ほか",
        "issues.separator" => "、",
        "lens.all" => "すべて",
        "lens.aria" => "レビューレイヤー",
        "lens.empty" => "表示するファイルはありません",
        "lens.implementation" => "実装",
        "lens.interface" => "インターフェース",
        "lens.menuAria" => "レビューレイヤー：{lens}",
        "lens.test" => "テスト",
        "lens.testHidden" => "テストファイルは非表示です",
        "list.more" => "他 {count} 件の変更リクエスト",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "専用のワークツリー内",
        "missing.kept" => {
            "ブランチ {branch} のワークツリーを元の場所に復元できます。削除前の未コミットの変更は復元できません"
        }
        "missing.leave" => "プロジェクトで続行",
        "missing.recreated" => {
            "ブランチ {branch} も削除されています。復元時はワークツリー作成時のコミットから再作成します。それ以降のコミットや未コミットの変更は復元されません"
        }
        "missing.restore" => "ワークツリーを復元",
        "missing.title" => "ワークツリーを利用できません",
        "missing.unknown" => {
            "ワークツリーの復元が未完了のため、ブランチ {branch} を確認できません。復元エラーを解消して再試行するか、プロジェクトで続行してください"
        }
        "missing.waiting" => {
            "ワークツリーを復元するかプロジェクトで続行すると、メッセージが送信されます"
        }
        "nameDialog.auto" => "自動生成の名前に戻す",
        "nameDialog.cancel" => "キャンセル",
        "nameDialog.close" => "閉じる",
        "nameDialog.confirm" => "保存",
        "nameDialog.field" => "ブランチ名",
        "nameDialog.hint" => {
            "最初のメッセージの送信時に {branch} からこのブランチを作成し、ワークツリーのディレクトリも同じ名前になります"
        }
        "nameDialog.hintHead" => {
            "最初のメッセージの送信時に現在の HEAD からこのブランチを作成し、ワークツリーのディレクトリも同じ名前になります"
        }
        "nameDialog.prefixOnly" => "プレフィックスの後に名前を入力してください",
        "nameDialog.retry" => "再試行",
        "nameDialog.retryTitle" => "ブランチ名を変更",
        "nameDialog.title" => "新しいブランチに名前を付ける",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "理由を表示",
        "restoration.prepare" => "ワークツリーを準備",
        "restoration.title" => "ワークツリーを復元中",
        "retry" => "再試行",
        "review.addComment" => "コメントを追加",
        "review.addToInput" => "入力欄に追加",
        "review.approve" => "承認",
        "review.browserDraft" => "ブラウザーの下書き",
        "review.browserDrafts" => {
            "{count} 件のコメントの下書きはこのブラウザーにのみ保存され、{forge} の保留中のレビューに含まれていません。先にレビューに追加するか削除してください。"
        }
        "review.cancel" => "キャンセル",
        "review.close" => "閉じる",
        "review.comment" => "コメントを入力…",
        "review.commentOnly" => "コメント",
        "review.confirmRetry" => "確認済み・再送信を許可",
        "review.decisionsLimited" => {
            "{forge} では、この {noun} にはコメントのみ可能で、承認や変更の要求はできません。"
        }
        "review.discard" => "レビューを破棄",
        "review.discardConfirm" => {
            "保留中のレビューとその {count} 件のコメントを破棄しますか？この操作は元に戻せません。"
        }
        "review.discarded" => "レビューを破棄しました",
        "review.discarding" => "破棄中…",
        "review.done" => "完了",
        "review.drafts" => "保留中のコメント（{count}）",
        "review.edit" => "編集",
        "review.failed" => "送信に失敗しました：{message}",
        "review.hostActions" => "{forge} コメントの操作",
        "review.inputFailed" => "入力欄に引用を追加できません。後でもう一度お試しください。",
        "review.loadFailed" => "下書きを読み込めません。ブラウザーのストレージを確認してください。",
        "review.outdated" => "コード更新済み",
        "review.pending" => "保留中",
        "review.publish" => "単独コメントを投稿",
        "review.published" => "{forge} に投稿しました",
        "review.publishing" => "投稿中…",
        "review.queue" => "レビューに追加",
        "review.quoted" => "入力欄に追加済み",
        "review.range" => "{range} にコメント",
        "review.recheck" => "{forge} で表示",
        "review.recordActions" => "{range} のコメントの操作",
        "review.recordRemoved" => "この表示から削除しました",
        "review.remove" => "削除",
        "review.removeRecord" => "この表示から削除",
        "review.requestChanges" => "変更を要求",
        "review.saveFailed" => {
            "レビューの下書きを保存できません。ブラウザーのストレージを確認してください。"
        }
        "review.selectLine" => "{line} 行を選択",
        "review.stale" => {
            "{noun} に新しいコミットがあります。更新してコメント行を選び直してください。"
        }
        "review.startReview" => "レビューを開始",
        "review.submit" => "レビューを送信",
        "review.submitted" => "レビューを送信しました",
        "review.submitting" => "送信中…",
        "review.summary" => "レビューの要約…",
        "review.summaryRequired" => "変更を要求するには、レビューの概要を入力してください。",
        "review.unknown" => "送信結果を確認できません。再投稿する前に {forge} を確認してください。",
        "review.unsupported" => "このホストはレビューの送信に対応していません。",
        "reviewPage.addToChat" => "チャットに追加",
        "reviewPage.addToChatFailed" => "チャットに追加できませんでした",
        "reviewPage.addedToChat" => "チャットに追加しました",
        "reviewPage.back" => "リストに戻る",
        "reviewPage.chat.headline" => "{name} をレビュー",
        "reviewPage.chat.mismatch" => {
            "現在のワークスペースは {repository} のチェックアウトではないため、Agent はこの変更リクエストのコードを読めません。"
        }
        "reviewPage.chat.new" => "新しい会話",
        "reviewPage.chat.openMain" => "メイン画面で開く",
        "reviewPage.chat.prompt.checks" => "失敗したチェックを説明",
        "reviewPage.chat.prompt.review" => "この変更リクエストをレビュー",
        "reviewPage.chat.prompt.test" => "チェックアウトして関連テストを実行",
        "reviewPage.chat.reference" => "変更リクエスト {name}：{title}\\n{url}",
        "reviewPage.chat.stageFailed" => "変更リクエストを会話に関連付けられませんでした",
        "reviewPage.chat.unavailable" => "会話を利用できません",
        "reviewPage.chat.workspaceFailed" => "このワークスペースを開けませんでした：{message}",
        "reviewPage.chatQuotes" => "送信待ちの引用 {count} 件",
        "reviewPage.copyTitle" => "タイトルをコピー",
        "reviewPage.countAria" => "レビュー待ちの変更リクエスト {count} 件",
        "reviewPage.created" => "{time}に作成",
        "reviewPage.description" => "説明",
        "reviewPage.descriptionEmpty" => "説明はありません",
        "reviewPage.descriptionFailed" => "説明を読み込めませんでした：{message}",
        "reviewPage.empty.search" => "一致する変更リクエストはありません",
        "reviewPage.empty.section" => "変更リクエストはありません",
        "reviewPage.filter" => "絞り込み",
        "reviewPage.filter.allRepositories" => "すべてのリポジトリ",
        "reviewPage.filter.back" => "戻る",
        "reviewPage.filter.compact" => "コンパクト",
        "reviewPage.filter.detailed" => "詳細",
        "reviewPage.filter.directOnly" => "自分への直接の依頼のみ",
        "reviewPage.filter.repository" => "リポジトリ",
        "reviewPage.filter.requests" => "レビュー依頼",
        "reviewPage.filter.teamRequests" => "チームへの依頼を含める",
        "reviewPage.filter.view" => "表示",
        "reviewPage.hideList" => "リストを隠す",
        "reviewPage.hint.approved" => "承認済み",
        "reviewPage.hint.approvedByYou" => "承認済み（自分）",
        "reviewPage.hint.changesRequested" => "変更が要求されています",
        "reviewPage.hint.rerequested" => "変更を要求済み · 再依頼あり",
        "reviewPage.hint.team" => "チーム {team}",
        "reviewPage.issuesMore" => "ほか {count} 件",
        "reviewPage.issuesMoreTruncated" => "ほか {count}+ 件",
        "reviewPage.labelSeparator" => "、",
        "reviewPage.labelsAll" => "すべてのラベル：{labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "{host} のリストを読み込めませんでした：{message}",
        "reviewPage.loadFailed" => "変更リクエストを読み込めませんでした",
        "reviewPage.loading" => "リストを読み込み中",
        "reviewPage.markdown.code" => "コード",
        "reviewPage.markdown.copied" => "コピーしました",
        "reviewPage.markdown.copy" => "コピー",
        "reviewPage.markdown.footnotes" => "脚注",
        "reviewPage.markdown.unwrap" => "折り返さない",
        "reviewPage.markdown.wrap" => "折り返す",
        "reviewPage.more" => "その他の操作",
        "reviewPage.noHosts" => "変更リクエストを一覧できるコードホストがありません",
        "reviewPage.noHostsHint" => {
            "GitHub コンポーネントを有効にすると、レビュー依頼、自分が作成したもの、自分に関係するものがここに一覧されます。"
        }
        "reviewPage.notFound" => "変更リクエストが存在しないか、アクセス権がありません",
        "reviewPage.openUrl" => "{url} を開く",
        "reviewPage.panel" => "コードレビュー",
        "reviewPage.quoteToChat" => "チャットで引用",
        "reviewPage.refresh" => "状態を更新",
        "reviewPage.requestReview" => "レビューを依頼",
        "reviewPage.search" => "検索、または変更リクエストのリンクを貼り付け",
        "reviewPage.section.authored" => "自分が作成",
        "reviewPage.section.involved" => "自分に関係",
        "reviewPage.section.reviewRequested" => "レビュー依頼",
        "reviewPage.select" => "変更リクエストを選択",
        "reviewPage.selectHint" => {
            "リストから選ぶか、検索欄に変更リクエストのリンクを貼り付けてください。"
        }
        "reviewPage.showAll" => "{count}件すべて表示",
        "reviewPage.showList" => "リストを表示",
        "reviewPage.signIn" => "{host} にサインインすると変更リクエストを一覧できます",
        "reviewPage.status" => "状態",
        "reviewPage.streamFailed" => "リストの接続が切れました",
        "reviewPage.tab.changes" => "変更",
        "reviewPage.tab.chat" => "チャット",
        "reviewPage.tab.summary" => "概要",
        "reviewPage.tabs" => "変更リクエストの詳細",
        "reviewPage.title" => "コードレビュー",
        "reviewPage.truncated" => "ほか {count} 件は未表示",
        "reviewPage.unrecognized" => "DSH はこのリンクのホストを認識できません",
        "reviewPage.unrecognizedHint" => {
            "有効なコードホストコンポーネントが扱うホストだけをここで開けます。"
        }
        "reviewPage.updated" => "{time}に更新",
        "reviewers.approved" => "承認済み",
        "reviewers.bot" => "bot",
        "reviewers.changesRequested" => "修正を依頼",
        "reviewers.codeOwner" => "コードオーナー",
        "reviewers.commented" => "コメント済み",
        "reviewers.dismissed" => "取り消し済み",
        "reviewers.empty" => "一致するメンバーはいません",
        "reviewers.loadFailed" => "メンバーを一覧できませんでした",
        "reviewers.loading" => "メンバーを読み込んでいます",
        "reviewers.none" => "レビュアーはまだいません",
        "reviewers.older" => "最新コミットより前",
        "reviewers.pending" => "レビュー待ち",
        "reviewers.requestMore" => "ほかの人にレビューを依頼…",
        "reviewers.rerequestAria" => "{login} にレビューを再依頼",
        "reviewers.search" => "メンバーを検索",
        "reviewers.suggested" => "おすすめ",
        "reviewers.team" => "チーム",
        "reviewers.truncated" => "レビュアーが多いため、すべてはブラウザーで確認してください",
        "settings.readOnly" => "このデプロイでは設定は読み取り専用で保存されます。",
        "settings.retainOnArchive.description" => {
            "オンにすると、セッションをアーカイブしてもそのセッションが作成したワークツリーを残します。オフにすると、クリーンで参照されていないワークツリーは削除され、ブランチとコミットは残ります。"
        }
        "settings.retainOnArchive.title" => "アーカイブ時にワークツリーを残す",
        "settings.save" => "保存",
        "settings.saveFailed" => {
            "このデプロイでは値が受け入れられませんでした。修正のために値はそのまま残されています。"
        }
        "settings.saving" => "保存中…",
        "settings.unavailable" => "ワークツリー設定を利用できません。",
        "signin.copy" => "ログインコマンドをコピー",
        "signin.copyShort" => "コピー",
        "signin.title" => "{host} へのログインが必要です",
        "signin.unavailable" => "{host} の変更リクエストを読み取れません",
        "stream.failed" => "変更リクエストパネルを読み込めませんでした",
        "tab.title" => "変更リクエスト",
        "tests.hide" => "テストファイルを非表示",
        "tests.hideHint" => {
            "テスト、スナップショット、ロケールファイル、ロックファイル、生成ファイルを表示しません"
        }
        "thread.author" => "作成者",
        "thread.back" => "変更に戻る",
        "thread.bot" => "bot",
        "thread.close" => "スレッド一覧を閉じる",
        "thread.codeBlock" => "コードブロック",
        "thread.collapse" => "折りたたむ",
        "thread.commentActions" => "{author} のコメントの操作",
        "thread.copied" => "コピーしました",
        "thread.copy" => "コピー",
        "thread.deleteConfirm" => "このコメントを削除しますか？",
        "thread.deleteLast" => {
            "このコメントを削除しますか？スレッド唯一のコメントのため、スレッドも削除されます。"
        }
        "thread.deletedAuthor" => "削除されたアカウント",
        "thread.deleting" => "削除中…",
        "thread.editAria" => "コメントを編集",
        "thread.elsewhereTag" => "選択したコミットにない",
        "thread.empty" => "レビュースレッドはまだありません",
        "thread.expand" => "展開",
        "thread.fileLevel" => "ファイルへのスレッド",
        "thread.filter.all" => "すべて",
        "thread.filter.resolved" => "解決済み",
        "thread.filter.unresolved" => "未解決",
        "thread.filterAria" => "スレッドを絞り込む",
        "thread.footnotes" => "脚注",
        "thread.hideOriginal" => "当時のファイルを閉じる",
        "thread.inputFailed" => {
            "入力欄にこのスレッドを追加できません。しばらくしてから再試行してください"
        }
        "thread.list" => "スレッド",
        "thread.listAria" => "レビュースレッド（全 {count} 件）",
        "thread.loadFailed" => "{forge} のスレッドを読み込めません：{message}",
        "thread.next" => "次の未解決のスレッドへ移動",
        "thread.none" => "この条件に一致するスレッドはありません",
        "thread.onCommit" => "{commit} 上",
        "thread.openAll" => "{forge} で表示",
        "thread.openOnHost" => "{forge} で表示",
        "thread.originalFailed" => "当時のファイルを読み込めません：{message}",
        "thread.originalLoading" => "当時のファイルを読み込み中…",
        "thread.originally" => "元の位置 {range}",
        "thread.outdatedSection" => {
            "古いスレッド {count} 件：後のコミットで該当コードが変更されました"
        }
        "thread.outdatedTag" => "古い",
        "thread.replies" => "返信 {count} 件",
        "thread.reply" => "返信",
        "thread.replyActions" => "返信のオプション",
        "thread.replyPlaceholder" => "返信…",
        "thread.resolve" => "スレッドを解決",
        "thread.resolvedRow" => "解決済みのスレッド · {author}",
        "thread.save" => "保存",
        "thread.saving" => "保存中…",
        "thread.treeCount" => "未解決のスレッド {count} 件",
        "thread.truncated" => "スレッドが多いため、最初の {count} 件のみ表示しています",
        "thread.unresolve" => "解決を取り消す",
        "thread.unresolvedAria" => {
            "{name} に未解決のスレッドが {count} 件あります。次のスレッドへ移動"
        }
        "thread.unresolvedCount" => "未解決 {count} 件",
        "thread.unwrap" => "行を折り返さない",
        "thread.viewOriginal" => "当時のファイルを表示",
        "thread.wrap" => "行を折り返す",
        "thread.writeFailed" => "{forge} はこの操作を実行しませんでした：{message}",
        "thread.writeStale" => {
            "{noun} に新しいコミットがあります。新しいヘッドでスレッドを再読み込みします。確認してから再試行してください。"
        }
        "thread.writeUnknown" => {
            "{forge} に反映されたか確認できません。スレッドを再読み込みしています。確認してから再試行してください。"
        }
        "thread.writeUnsupported" => "このホストでは、ここからスレッドを変更できません。",
        "time.days" => "{n} 日前",
        "time.finished" => "{state} · {time}",
        "time.hours" => "{n} 時間前",
        "time.minutes" => "{n} 分前",
        "time.months" => "{n} か月前",
        "time.now" => "たった今",
        "time.short.days" => "{n}日",
        "time.short.hours" => "{n}時間",
        "time.short.minutes" => "{n}分",
        "time.short.months" => "{n}か月",
        "time.short.now" => "今",
        "time.short.years" => "{n}年",
        "time.years" => "{n} 年前",
        "toast.actionUnknown" => {
            "{name} への操作が反映されたか確認できませんでした。もう一度試す前にブラウザーで確認してください。"
        }
        "toast.archiveCleanupFailed" => {
            "アーカイブしましたが、ワークツリーの削除に失敗しました。ブランチは保持されています。ワークツリーを確認してください。"
        }
        "toast.archiveCleanupScheduled" => "アーカイブしました。ワークツリーを削除します",
        "toast.branchUpdateFailed" => "ブランチを更新できませんでした：{message}",
        "toast.branchUpdateStale" => {
            "{name} に新しいコミットがあります。確認してから更新してください。"
        }
        "toast.branchUpdated" => "{name} のブランチの更新を開始しました",
        "toast.branchesFailed" => "ブランチを読み取れませんでした",
        "toast.copied" => "リンクをコピーしました",
        "toast.copyFailed" => "コピーに失敗しました",
        "toast.expandFailed" => "未変更の行を表示できませんでした：{message}",
        "toast.expandStale" => {
            "変更の読み取り後にファイルが更新されています。更新してから展開してください"
        }
        "toast.leaveFailed" => {
            "プロジェクトディレクトリに切り替えられませんでした。再試行してください"
        }
        "toast.markReadyFailed" => "レビュー可能にできませんでした：{message}",
        "toast.markedReady" => "{name} をレビュー可能にしました",
        "toast.mergeFailed" => "マージできませんでした：{message}",
        "toast.mergeStale" => "{name} に新しいコミットがあります。確認してからマージしてください",
        "toast.merged" => "{name} をマージしました",
        "toast.pathCopied" => "パスをコピーしました",
        "toast.promptFailed" => "メッセージを送信できませんでした",
        "toast.prompted" => "送信しました：{text}",
        "toast.refreshFailed" => "更新できませんでした",
        "toast.removeFailed" => "削除できませんでした",
        "toast.removed" => "このセッションから {name} を削除しました",
        "toast.rerunFailed" => "チェックを再実行できませんでした：{message}",
        "toast.rerunRequested" => "{name} のチェックの再実行を依頼しました",
        "toast.rerunStale" => {
            "{name} に新しいコミットがあります。新しいコミットのチェックを確認してから再実行してください。"
        }
        "toast.restoreFailed" => "ワークツリーを復元できませんでした：{message}",
        "toast.restored" => "ワークツリーを復元しました",
        "toast.reviewRequestFailed" => "レビューを依頼できませんでした：{message}",
        "toast.reviewRequested" => "{login} に {name} のレビューを依頼しました",
        "toast.undo" => "元に戻す",
        "toast.undoFailed" => "元に戻せませんでした",
        "toast.worktreeFailed" => "ワークツリーの設定を変更できませんでした",
        "toast.worktreeStarted" => "セッションが開始済みのため、ワークツリーに切り替えられません",
        "viewed.aria" => "{name} を確認済みにする",
        "viewed.changed" => "確認後に変更あり",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "中のファイルはすべて確認済み",
        "viewed.hint" => "V キーで現在のファイルを切り替え",
        "viewed.hintHost" => "{forge} に保存 · V キーで現在のファイルを切り替え",
        "viewed.label" => "確認済み",
        "viewed.progress" => "確認済み {viewed} / {total}",
        "viewed.progressAria" => "確認済みのファイル",
        "viewed.readFailed" => {
            "{forge} の確認済み状態を読み込めないため、ファイルに印を付けられません：{message}"
        }
        "viewed.saveFailed" => "確認済みの状態を保存できませんでした",
        "viewed.saving" => "{forge} に保存しています…",
        "viewed.syncFailed" => "確認済みの印を {forge} に保存できませんでした：{message}",
        "viewed.syncStale" => {
            "{noun} に新しいコミットがあるため、確認済みの印は保存されていません。更新してからもう一度付けてください。"
        }
        "viewed.syncUnknown" => {
            "確認済みの印が保存されたか確認できませんでした：{message}。更新すると実際の状態を確認できます。"
        }
        "viewed.unavailable" => "{forge} の確認済み状態を読み込めませんでした",
        "worktree.base" => "基点 {branch}",
        "worktree.baseHead" => "現在の HEAD を基点にする",
        "worktree.blocked.outside-writable-root" => {
            "このワークスペースの Git データが書き込み可能なディレクトリ外にあります。ワークスペース自体がワークツリーである場合などは、まだワークツリーを使用できません"
        }
        "worktree.blocked.read-only" => "読み取り専用のセッションではワークツリーを使用できません",
        "worktree.currentBranch" => "現在",
        "worktree.currentBranchTip" => "現在のブランチ：{branch}",
        "worktree.detachedTip" => "ブランチ上にありません · {commit}",
        "worktree.hint" => {
            "このセッションを専用のワークツリーで実行します。送信時に選択したブランチから新しいブランチを作成するため、変更やコミットはプロジェクトディレクトリに影響しません"
        }
        "worktree.label" => "新しいワークツリー",
        "worktree.name.add" => "新しいブランチに名前を付ける…",
        "worktree.name.auto" => "自動生成",
        "worktree.name.label" => "新しいブランチ名",
        "worktree.namedTip" => "新しいブランチ {name}、基点 {branch}",
        "worktree.namedTipHead" => "新しいブランチ {name}、基点は現在の HEAD",
        "worktree.pinned" => "現在のブランチとリモートのデフォルト",
        "worktree.remoteDefault" => "リモートのデフォルト",
        "worktree.remoteGroup" => "リモート · {remote}",
        _ => return None,
    })
}

fn es(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "Este archivo tiene {count} anotaciones más que no se muestran",
        "annotation.outdated" => "Anotaciones sobre un cambio anterior · {count}",
        "branch.behind" => "Por detrás de {base}",
        "branch.changed" => "Llegaron nuevos commits. Revísalos y vuelve a abrir este menú.",
        "branch.confirm" => "Confirmar actualización",
        "branch.linked" => "Árbol de trabajo: {path}",
        "branch.method.merge" => "Actualizar con commit de fusión",
        "branch.method.rebase" => "Actualizar con rebase",
        "branch.missing" => "Árbol de trabajo no disponible: {path}",
        "branch.note.merge" => "Añade un commit de fusión a la rama",
        "branch.note.rebase" => {
            "Hace rebase de los commits de la rama sobre {base} y los reescribe"
        }
        "branch.project" => "Directorio del proyecto: {path}",
        "branch.update" => "Actualizar rama",
        "branch.updateTitle" => "Actualizar {head} con los nuevos commits de {base}",
        "branch.worktree" => "Árbol de trabajo (desde {base}): {path}",
        "branchName.at" => "Una rama no puede llamarse «@»",
        "branchName.at-brace" => "El nombre de una rama no puede contener «@{»",
        "branchName.character" => "El nombre de una rama no puede contener ~ ^ : ? * [ ni \\",
        "branchName.dot-segment" => "Ninguna parte entre barras puede empezar por «.»",
        "branchName.double-dot" => "El nombre de una rama no puede contener «..»",
        "branchName.double-slash" => "El nombre de una rama no puede contener «//»",
        "branchName.empty" => "Escribe un nombre de rama",
        "branchName.exists" => "Ya existe una rama llamada {name}",
        "branchName.invalid" => "Git no acepta este nombre de rama",
        "branchName.leading-dash" => "El nombre de una rama no puede empezar por «-»",
        "branchName.leading-slash" => "El nombre de una rama no puede empezar por «/»",
        "branchName.lock-segment" => "Ninguna parte entre barras puede terminar en «.lock»",
        "branchName.space" => "El nombre de una rama no puede contener espacios",
        "branchName.trailing-dot" => "El nombre de una rama no puede terminar en «.»",
        "branchName.trailing-slash" => "El nombre de una rama no puede terminar en «/»",
        "change.actions" => "Acciones de {name}",
        "change.check.queued" => "En cola",
        "change.check.running" => "En curso",
        "change.checks.cancelled" => "{count} canceladas",
        "change.checks.failed" => "{count} fallidas",
        "change.checks.loadFailed" => "No se pudieron cargar más comprobaciones: {message}",
        "change.checks.loading" => "Cargando más comprobaciones",
        "change.checks.other" => "{count} más",
        "change.checks.passed" => "{count} superadas",
        "change.checks.retry" => "Reintentar cargar comprobaciones",
        "change.checks.running" => "{count} en curso",
        "change.checks.truncated" => "{count} comprobaciones cargadas; hay más",
        "change.ci.cancelled" => "{count} comprobaciones canceladas",
        "change.ci.failed" => "{count} comprobaciones fallidas",
        "change.ci.failedUnlisted" => "Comprobaciones fallidas",
        "change.ci.none" => "Sin comprobaciones",
        "change.ci.passed" => "Comprobaciones superadas",
        "change.ci.running" => "Comprobaciones en curso",
        "change.collapse" => "Contraer {name}",
        "change.copy" => "Copiar enlace de la solicitud",
        "change.expand" => "Expandir {name}",
        "change.failure.notFound" => "La solicitud no existe o no tienes acceso",
        "change.failure.rateLimited" => {
            "El servidor de código está limitando las solicitudes; se reintentará en breve"
        }
        "change.failure.unauthenticated" => "Inicia sesión para ver su estado",
        "change.failure.unavailable" => "No se pudo leer el estado de la solicitud",
        "change.flag.changesRequested" => "Cambios solicitados",
        "change.flag.conflicting" => "Conflictos",
        "change.flag.draft" => "Borrador",
        "change.markReady" => "Lista para revisión",
        "change.merge" => "Fusionar",
        "change.merge.conflicting" => "Conflictos con {base}",
        "change.merge.mergeable" => "Sin conflictos",
        "change.merge.unknown" => "Buscando conflictos",
        "change.mergeChanged" => {
            "Hay nuevos commits. Revísalos antes de volver a abrir el menú de fusión"
        }
        "change.mergeConfirm" => "Confirmar fusión",
        "change.mergeMethod.merge" => "Crear un commit de fusión",
        "change.mergeMethod.rebase" => "Rebasar y fusionar",
        "change.mergeMethod.squash" => "Fusionar con squash",
        "change.mergeNote.merge" => "Conservar todos los commits y añadir uno de fusión",
        "change.mergeNote.rebase" => "Aplicar cada commit sobre {base}",
        "change.mergeNote.squash" => "Combinar todos los commits en uno",
        "change.mergeTitle" => "Fusionar {name} en {base}",
        "change.mergedTo" => "Fusionada en {base}",
        "change.number" => "#{number}",
        "change.remove" => "Quitar de esta sesión",
        "change.review.approved" => "Aprobada",
        "change.review.changesRequested" => "Cambios solicitados",
        "change.review.none" => "Sin revisión solicitada",
        "change.review.required" => "Revisión requerida",
        "change.row.changes" => "Cambios",
        "change.row.checks" => "Comprobaciones",
        "change.row.merge" => "Fusionar",
        "change.row.review" => "Revisión",
        "change.state.blocked" => "Requiere atención",
        "change.state.closed" => "Cerrada",
        "change.state.draft" => "Borrador",
        "change.state.merged" => "Fusionada",
        "change.state.open" => "Abierta",
        "change.state.unknown" => "Desconocida",
        "change.stateAria" => "Estado de la solicitud: {state}",
        "change.threads" => "{count} conversaciones sin resolver",
        "change.unserved" => {
            "Este servicio de código aún no permite consultar el estado de las solicitudes"
        }
        "change.view" => "Abrir en el navegador",
        "change.viewChanges" => "Ver cambios",
        "change.viewChangesAria" => {
            "Ver cambios de {name}: {added} líneas añadidas y {deleted} eliminadas"
        }
        "changes.local.actions" => "Acciones de los cambios locales",
        "changes.local.create" => "Crear solicitud de cambio",
        "changes.local.prompt" => "Crea una solicitud de cambio con los cambios de esta sesión",
        "changes.local.summary" => "Cambios locales · {count} archivos",
        "changes.local.title" => "Cambios locales",
        "changes.local.viewAria" => {
            "Cambios locales · {count} archivos, {added} líneas añadidas y {deleted} eliminadas"
        }
        "checkout.detached" => "Sin rama activa",
        "checkout.failed" => "No se pudo leer la información de Git",
        "checkout.none" => "Este directorio no es un repositorio Git",
        "checkout.project" => "Directorio del proyecto",
        "checkout.projectActions" => "Acciones del directorio del proyecto",
        "checkout.restore" => "Restaurar",
        "checkout.worktree" => "Árbol de trabajo",
        "checkout.worktreeActions" => "Acciones del directorio del worktree",
        "checkout.worktreeFrom" => "Árbol de trabajo · desde {base}",
        "checks.allPassed" => "Las {count} comprobaciones se superaron",
        "checks.group.cancelled" => "Canceladas",
        "checks.group.failed" => "Fallidas",
        "checks.group.other" => "Omitidas y otras",
        "checks.group.passed" => "Superadas",
        "checks.group.running" => "En curso",
        "checks.rerunFailed" => "Repetir fallidas",
        "checks.showQuiet" => "Mostrar {count} más (superadas, omitidas)",
        "commits.all" => "Todos los commits",
        "commits.aria" => "Commits mostrados: {commits}",
        "commits.count" => "{count} commits",
        "commits.failed" => "No se pudieron cargar los commits",
        "commits.loading" => "Cargando commits…",
        "commits.missing" => "Los commits seleccionados ya no están incluidos",
        "commits.notLinear" => "Estos commits no están en una misma línea del historial",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Mantén Mayús para seleccionar commits consecutivos",
        "commits.showAll" => "Ver todos los commits",
        "commits.truncatedNewest" => "Solo se muestran los {count} commits más recientes",
        "commits.truncatedOldest" => "Solo se muestran los {count} commits más antiguos",
        "connection.detail" => {
            "La información de Git y de las solicitudes de cambio puede estar desactualizada"
        }
        "connection.title" => "Las actualizaciones de estado se detuvieron",
        "creation.base" => "Desde",
        "creation.branch" => "Rama",
        "creation.cancel" => "Cancelar",
        "creation.checkout" => "Extraer archivos",
        "creation.details" => "Más detalles",
        "creation.error" => "Razón",
        "creation.failed" => "No se pudo crear el árbol de trabajo",
        "creation.fetch" => "Obtener {branch}",
        "creation.head" => "HEAD actual",
        "creation.prepare" => "Crear la rama",
        "creation.rename" => "Cambiar nombre",
        "creation.retry" => "Reintentar",
        "creation.skip" => "Continuar sin árbol de trabajo",
        "creation.stopped" => "Creación del árbol de trabajo detenida",
        "creation.title" => "Creando el árbol de trabajo",
        "creation.useFetched" => "Usar la última versión obtenida",
        "creation.waiting" => "El mensaje se enviará cuando exista el árbol de trabajo",
        "diff.allFiles" => "Los {count} archivos",
        "diff.allFilesLoading" => "Todos los archivos",
        "diff.badgeUncommitted" => "Sin confirmar",
        "diff.base.aria" => "Rama base: {base}",
        "diff.base.automatic" => "Predeterminada",
        "diff.base.empty" => "No hay ramas coincidentes",
        "diff.base.loading" => "Leyendo ramas…",
        "diff.base.local" => "Ramas locales",
        "diff.base.note" => {
            "Comparado con la base de fusión de HEAD y la rama elegida, incluidos los cambios sin confirmar"
        }
        "diff.base.remote" => "Ramas remotas",
        "diff.base.search" => "Buscar ramas",
        "diff.base.uncommitted" => "Incluye los cambios sin confirmar",
        "diff.base.worktree" => "Inicio del árbol de trabajo",
        "diff.baseMissing" => "No se encontró la rama base {base}; puede que se haya eliminado",
        "diff.baseUnrelated" => "{base} no comparte historial con HEAD",
        "diff.binary" => "Archivo binario; no se pueden mostrar sus cambios",
        "diff.binaryLabel" => "Binario",
        "diff.collapseAll" => "Contraer todos los archivos",
        "diff.copyPath" => "Copiar ruta",
        "diff.deletedFile" => "Eliminado",
        "diff.empty" => "Sin cambios",
        "diff.error" => "No se pudieron leer los cambios",
        "diff.expandAll" => "Expandir todos los archivos",
        "diff.expandDown" => "Expandir {count} líneas hacia abajo",
        "diff.expandUp" => "Expandir {count} líneas hacia arriba",
        "diff.fileTooLarge" => "Este archivo es demasiado grande para mostrarlo",
        "diff.fileTree" => "Árbol de archivos",
        "diff.filterConfigFailed" => {
            "No se pudo leer toda la configuración de filtros de Git. No se realizó la comparación. Comprueba la configuración de Git y el límite de salida, y vuelve a intentarlo."
        }
        "diff.filterFiles" => "Filtrar archivos…",
        "diff.hideFileTree" => "Ocultar árbol de archivos",
        "diff.largeCollapsed" => "Archivo grande: {count} líneas modificadas contraídas",
        "diff.loading" => "Leyendo los cambios…",
        "diff.moreActions" => "Más acciones para {name}",
        "diff.moreOptions" => "Más opciones de vista",
        "diff.moveFileTreeRight" => "Mover árbol de archivos a la derecha",
        "diff.newFile" => "Archivo nuevo",
        "diff.noForkPoint" => {
            "No se encontró el punto de bifurcación de esta rama; elige una rama base u otro ámbito"
        }
        "diff.noMatchingFiles" => "No hay archivos coincidentes",
        "diff.nowrap" => "No ajustar líneas largas",
        "diff.omitted" => "No se muestran otros {count} archivos sin seguimiento",
        "diff.openFileInBrowser" => "Ver archivo en el navegador",
        "diff.openFileInSidebar" => "Abrir el archivo completo en la barra lateral",
        "diff.refresh" => "Actualizar cambios",
        "diff.renamed" => "Renombrado desde {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Cambiar el ancho del árbol",
        "diff.scope.branch" => "Rama",
        "diff.scope.staged" => "Preparado",
        "diff.scope.uncommitted" => "Sin confirmar",
        "diff.scope.unstaged" => "Sin preparar",
        "diff.scopeNote.staged" => "Índice comparado con HEAD",
        "diff.scopeNote.uncommitted" => {
            "Comparado con HEAD, incluidos los archivos sin seguimiento"
        }
        "diff.scopeNote.unstaged" => {
            "Comparado con el índice, incluidos los archivos sin seguimiento"
        }
        "diff.showFileTreeLeft" => "Mostrar árbol de archivos a la izquierda",
        "diff.split" => "Mostrar en paralelo",
        "diff.splitAria" => "Vista en paralelo",
        "diff.stale" => {
            "La rama local tiene {count} commits sin enviar; se muestran los cambios de la solicitud"
        }
        "diff.tab" => "Cambios",
        "diff.tabNumbered" => "Cambios en #{number}",
        "diff.tooLarge" => "Estos cambios son demasiado grandes para mostrarlos aquí",
        "diff.unchanged" => "{count} líneas sin cambios",
        "diff.unchangedRest" => "Líneas restantes sin cambios",
        "diff.unified" => "Mostrar en una columna",
        "diff.useAutomaticBase" => "Usar la rama base predeterminada",
        "diff.viewInBrowser" => "Ver en el navegador",
        "diff.wrap" => "Ajustar líneas largas",
        "diff.wrapAria" => "Ajustar líneas",
        "duration.hours" => "{hours} h {minutes} min",
        "duration.minutes" => "{minutes} min {seconds} s",
        "duration.seconds" => "{seconds}s",
        "filterLens.aria" => "Lente de filtro",
        "filterLens.chosenAria" => "Lente de filtro: {lens}",
        "filterLens.clear" => "Quitar lente",
        "filterLens.failed" => "La lente «{lens}» no terminó: {message}",
        "filterLens.folded" => "{count} cambios no relacionados con «{lens}» plegados",
        "filterLens.heading" => "Lentes de filtro",
        "filterLens.interrupted" => "La lente «{lens}» se interrumpió antes de terminar",
        "filterLens.label" => "Lente",
        "filterLens.none" => "Sin lente",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "Se quitó la lente «{lens}»",
        "filterLens.stale" => {
            "Los cambios se volvieron a leer; actualiza para filtrarlos por «{lens}»"
        }
        "filterLens.unfold" => "Mostrar",
        "fold.less" => "Mostrar menos",
        "fold.more" => "Mostrar {count} más",
        "fold.name" => "{label} (solicitudes de cambio)",
        "header.attention" => "Las solicitudes de cambio de esta sesión requieren atención",
        "issues.aria" => "Abrir incidencia {label}: {title}",
        "issues.label" => "Incidencias vinculadas",
        "issues.more" => " y más",
        "issues.separator" => ", ",
        "lens.all" => "Todos",
        "lens.aria" => "Capa de revisión",
        "lens.empty" => "No hay archivos que mostrar",
        "lens.implementation" => "Implementación",
        "lens.interface" => "Interfaz",
        "lens.menuAria" => "Capa de revisión: {lens}",
        "lens.test" => "Pruebas",
        "lens.testHidden" => "Los archivos de prueba están ocultos",
        "list.more" => "{count} solicitudes de cambio más",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "En su propio árbol de trabajo",
        "missing.kept" => {
            "Se puede restaurar el árbol de la rama {branch} en su ubicación original. Los cambios sin confirmar anteriores a su eliminación no se pueden recuperar"
        }
        "missing.leave" => "Continuar en el proyecto",
        "missing.recreated" => {
            "La rama {branch} también se eliminó. Se recreará desde el commit inicial del árbol, sin los commits posteriores ni los cambios sin confirmar"
        }
        "missing.restore" => "Restaurar árbol de trabajo",
        "missing.title" => "El árbol de trabajo no está disponible",
        "missing.unknown" => {
            "La restauración está incompleta y no se puede consultar la rama {branch}. Resuelve el error y reintenta, o continúa en el proyecto"
        }
        "missing.waiting" => {
            "El mensaje se enviará cuando restaures el árbol o continúes en el proyecto"
        }
        "nameDialog.auto" => "Usar un nombre generado",
        "nameDialog.cancel" => "Cancelar",
        "nameDialog.close" => "Cerrar",
        "nameDialog.confirm" => "Guardar",
        "nameDialog.field" => "Nombre de la rama",
        "nameDialog.hint" => {
            "El primer mensaje crea esta rama desde {branch}; el directorio del árbol de trabajo toma su nombre"
        }
        "nameDialog.hintHead" => {
            "El primer mensaje crea esta rama desde el HEAD actual; el directorio del árbol de trabajo toma su nombre"
        }
        "nameDialog.prefixOnly" => "Escribe un nombre después del prefijo",
        "nameDialog.retry" => "Reintentar",
        "nameDialog.retryTitle" => "Cambiar el nombre de la rama",
        "nameDialog.title" => "Poner nombre a la rama nueva",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Ver el motivo",
        "restoration.prepare" => "Preparar el árbol de trabajo",
        "restoration.title" => "Restaurando el árbol de trabajo",
        "retry" => "Reintentar",
        "review.addComment" => "Añadir comentario",
        "review.addToInput" => "Añadir al campo de entrada",
        "review.approve" => "Aprobar",
        "review.browserDraft" => "Borrador del navegador",
        "review.browserDrafts" => {
            "{count} borradores de comentarios solo están guardados en este navegador, no en tu revisión pendiente de {forge}. Añádelos a la revisión o elimínalos primero."
        }
        "review.cancel" => "Cancelar",
        "review.close" => "Cerrar",
        "review.comment" => "Escribe un comentario…",
        "review.commentOnly" => "Comentar",
        "review.confirmRetry" => "Comprobado; permitir reenvío",
        "review.decisionsLimited" => {
            "{forge} te permite comentar este {noun}, pero no aprobarlo ni solicitar cambios."
        }
        "review.discard" => "Descartar revisión",
        "review.discardConfirm" => {
            "¿Descartar tu revisión pendiente y sus {count} comentarios? No se puede deshacer."
        }
        "review.discarded" => "Revisión descartada",
        "review.discarding" => "Descartando…",
        "review.done" => "Listo",
        "review.drafts" => "Comentarios pendientes ({count})",
        "review.edit" => "Editar",
        "review.failed" => "Error al enviar: {message}",
        "review.hostActions" => "Opciones de comentario de {forge}",
        "review.inputFailed" => "No se puede añadir la referencia. Inténtalo más tarde.",
        "review.loadFailed" => {
            "No se pudieron leer los borradores. Comprueba el almacenamiento del navegador."
        }
        "review.outdated" => "Código actualizado",
        "review.pending" => "Pendiente",
        "review.publish" => "Publicar comentario individual",
        "review.published" => "Publicado en {forge}",
        "review.publishing" => "Publicando…",
        "review.queue" => "Añadir a la revisión",
        "review.quoted" => "Añadido al campo de entrada",
        "review.range" => "Comentar {range}",
        "review.recheck" => "Ver en {forge}",
        "review.recordActions" => "Acciones del comentario en {range}",
        "review.recordRemoved" => "Se quitó",
        "review.remove" => "Eliminar",
        "review.removeRecord" => "Quitar",
        "review.requestChanges" => "Solicitar cambios",
        "review.saveFailed" => {
            "No se pudo guardar el borrador. Comprueba el almacenamiento del navegador."
        }
        "review.selectLine" => "Seleccionar línea {line}",
        "review.stale" => {
            "El {noun} tiene nuevos commits. Actualiza y vuelve a seleccionar las líneas."
        }
        "review.startReview" => "Iniciar revisión",
        "review.submit" => "Enviar revisión",
        "review.submitted" => "Revisión enviada",
        "review.submitting" => "Enviando…",
        "review.summary" => "Resumen de la revisión…",
        "review.summaryRequired" => "Escribe un resumen de la revisión para solicitar cambios.",
        "review.unknown" => {
            "El resultado del envío es desconocido. Comprueba {forge} antes de volver a publicar."
        }
        "review.unsupported" => "Este servicio no admite el envío de revisiones.",
        "reviewPage.addToChat" => "Añadir al chat",
        "reviewPage.addToChatFailed" => "No se pudo añadir al chat",
        "reviewPage.addedToChat" => "Añadido al chat",
        "reviewPage.back" => "Volver a la lista",
        "reviewPage.chat.headline" => "Revisar {name}",
        "reviewPage.chat.mismatch" => {
            "El espacio de trabajo no es una copia de {repository}, así que el Agent no puede leer el código de esta solicitud de cambio."
        }
        "reviewPage.chat.new" => "Nueva conversación",
        "reviewPage.chat.openMain" => "Abrir en la vista principal",
        "reviewPage.chat.prompt.checks" => "Explicar las comprobaciones fallidas",
        "reviewPage.chat.prompt.review" => "Revisar esta solicitud de cambio",
        "reviewPage.chat.prompt.test" => "Extraer y ejecutar las pruebas relacionadas",
        "reviewPage.chat.reference" => "Solicitud de cambio {name}: {title}\\n{url}",
        "reviewPage.chat.stageFailed" => {
            "No se pudo vincular la solicitud de cambio a la conversación"
        }
        "reviewPage.chat.unavailable" => "Conversación no disponible",
        "reviewPage.chat.workspaceFailed" => "No se pudo abrir este espacio de trabajo: {message}",
        "reviewPage.chatQuotes" => "{count} citas por enviar",
        "reviewPage.copyTitle" => "Copiar título",
        "reviewPage.countAria" => "{count} solicitudes de cambio esperan tu revisión",
        "reviewPage.created" => "Creada {time}",
        "reviewPage.description" => "Descripción",
        "reviewPage.descriptionEmpty" => "Sin descripción",
        "reviewPage.descriptionFailed" => "No se pudo leer la descripción: {message}",
        "reviewPage.empty.search" => "Ninguna solicitud de cambio coincide",
        "reviewPage.empty.section" => "No hay solicitudes de cambio",
        "reviewPage.filter" => "Filtrar",
        "reviewPage.filter.allRepositories" => "Todos los repositorios",
        "reviewPage.filter.back" => "Atrás",
        "reviewPage.filter.compact" => "Compacta",
        "reviewPage.filter.detailed" => "Detallada",
        "reviewPage.filter.directOnly" => "Solo solicitudes dirigidas a mí",
        "reviewPage.filter.repository" => "Repositorio",
        "reviewPage.filter.requests" => "Solicitudes de revisión",
        "reviewPage.filter.teamRequests" => "Incluir solicitudes a equipos",
        "reviewPage.filter.view" => "Vista",
        "reviewPage.hideList" => "Ocultar lista",
        "reviewPage.hint.approved" => "Aprobada",
        "reviewPage.hint.approvedByYou" => "Aprobaste",
        "reviewPage.hint.changesRequested" => "Cambios solicitados",
        "reviewPage.hint.rerequested" => "Pediste cambios · Se volvió a solicitar",
        "reviewPage.hint.team" => "Equipo {team}",
        "reviewPage.issuesMore" => "y {count} más",
        "reviewPage.issuesMoreTruncated" => "y {count}+ más",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "Todas las etiquetas: {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "No se pudo leer la lista de {host}: {message}",
        "reviewPage.loadFailed" => "No se pudo leer la solicitud de cambio",
        "reviewPage.loading" => "Leyendo las listas",
        "reviewPage.markdown.code" => "Código",
        "reviewPage.markdown.copied" => "Copiado",
        "reviewPage.markdown.copy" => "Copiar",
        "reviewPage.markdown.footnotes" => "Notas al pie",
        "reviewPage.markdown.unwrap" => "No ajustar líneas",
        "reviewPage.markdown.wrap" => "Ajustar líneas",
        "reviewPage.more" => "Más acciones",
        "reviewPage.noHosts" => "Ningún servicio de código lista solicitudes de cambio",
        "reviewPage.noHostsHint" => {
            "Activa el componente de GitHub para listar las solicitudes de cambio que piden tu revisión, las que creaste y las que te involucran."
        }
        "reviewPage.notFound" => "La solicitud de cambio no existe o no tienes acceso",
        "reviewPage.openUrl" => "Abrir {url}",
        "reviewPage.panel" => "Revisión de código",
        "reviewPage.quoteToChat" => "Citar en el chat",
        "reviewPage.refresh" => "Actualizar estado",
        "reviewPage.requestReview" => "Solicitar revisión",
        "reviewPage.search" => "Busca o pega un enlace de solicitud de cambio",
        "reviewPage.section.authored" => "Creadas por mí",
        "reviewPage.section.involved" => "Me involucran",
        "reviewPage.section.reviewRequested" => "Revisión solicitada",
        "reviewPage.select" => "Selecciona una solicitud de cambio",
        "reviewPage.selectHint" => {
            "Elige una de la lista o pega un enlace de solicitud de cambio en la búsqueda."
        }
        "reviewPage.showAll" => "Mostrar los {count}",
        "reviewPage.showList" => "Mostrar lista",
        "reviewPage.signIn" => "Inicia sesión en {host} para listar tus solicitudes de cambio",
        "reviewPage.status" => "Estado",
        "reviewPage.streamFailed" => "La conexión de la lista terminó",
        "reviewPage.tab.changes" => "Cambios",
        "reviewPage.tab.chat" => "Chat",
        "reviewPage.tab.summary" => "Resumen",
        "reviewPage.tabs" => "Detalles de la solicitud de cambio",
        "reviewPage.title" => "Revisión de código",
        "reviewPage.truncated" => "{count} más sin listar",
        "reviewPage.unrecognized" => "DSH no reconoce el host de este enlace",
        "reviewPage.unrecognizedHint" => {
            "Aquí solo se abren hosts que atiende un componente de servicio de código activado."
        }
        "reviewPage.updated" => "Actualizada {time}",
        "reviewers.approved" => "Aprobado",
        "reviewers.bot" => "Bot",
        "reviewers.changesRequested" => "Cambios pedidos",
        "reviewers.codeOwner" => "Propietario del código",
        "reviewers.commented" => "Comentó",
        "reviewers.dismissed" => "Descartada",
        "reviewers.empty" => "Ninguna persona coincide",
        "reviewers.loadFailed" => "No se pudo listar a las personas",
        "reviewers.loading" => "Cargando personas",
        "reviewers.none" => "Aún no hay revisores",
        "reviewers.older" => "Anterior al último commit",
        "reviewers.pending" => "Pendiente",
        "reviewers.requestMore" => "Pedir revisión a otra persona…",
        "reviewers.rerequestAria" => "Volver a pedir revisión a {login}",
        "reviewers.search" => "Buscar personas",
        "reviewers.suggested" => "Sugerido",
        "reviewers.team" => "Equipo",
        "reviewers.truncated" => {
            "No se muestran todos los revisores; abre la solicitud para verlos"
        }
        "settings.readOnly" => {
            "Esta implementación guarda la configuración en modo de solo lectura."
        }
        "settings.retainOnArchive.description" => {
            "Si está activado, archivar una sesión conserva el árbol de trabajo que creó; si está desactivado, un árbol de trabajo limpio y sin referencias se elimina, y la rama y sus commits se conservan."
        }
        "settings.retainOnArchive.title" => "Conservar los árboles de trabajo al archivar",
        "settings.save" => "Guardar",
        "settings.saveFailed" => {
            "La implementación no aceptó estos valores; se dejaron para que los corrijas."
        }
        "settings.saving" => "Guardando…",
        "settings.unavailable" => "La configuración del árbol de trabajo no está disponible.",
        "signin.copy" => "Copiar comando de inicio de sesión",
        "signin.copyShort" => "Copiar",
        "signin.title" => "Inicia sesión en {host}",
        "signin.unavailable" => "No se pueden leer las solicitudes de cambio de {host}",
        "stream.failed" => "No se pudo cargar el panel de solicitudes de cambio",
        "tab.title" => "Solicitudes de cambio",
        "tests.hide" => "Ocultar archivos de prueba",
        "tests.hideHint" => {
            "Oculta pruebas, instantáneas, archivos de idioma, archivos de bloqueo y archivos generados"
        }
        "thread.author" => "Autor",
        "thread.back" => "Volver a los cambios",
        "thread.bot" => "bot",
        "thread.close" => "Cerrar la lista de hilos",
        "thread.codeBlock" => "Bloque de código",
        "thread.collapse" => "Contraer",
        "thread.commentActions" => "Acciones del comentario de {author}",
        "thread.copied" => "Copiado",
        "thread.copy" => "Copiar",
        "thread.deleteConfirm" => "¿Eliminar este comentario?",
        "thread.deleteLast" => {
            "¿Eliminar este comentario? Es el único del hilo, así que también se elimina el hilo."
        }
        "thread.deletedAuthor" => "Cuenta eliminada",
        "thread.deleting" => "Eliminando…",
        "thread.editAria" => "Editar comentario",
        "thread.elsewhereTag" => "No está en los commits elegidos",
        "thread.empty" => "Aún no hay hilos de revisión",
        "thread.expand" => "Expandir",
        "thread.fileLevel" => "Hilo del archivo",
        "thread.filter.all" => "Todos",
        "thread.filter.resolved" => "Resueltos",
        "thread.filter.unresolved" => "Sin resolver",
        "thread.filterAria" => "Filtrar hilos",
        "thread.footnotes" => "Notas a pie de página",
        "thread.hideOriginal" => "Ocultar el archivo de ese commit",
        "thread.inputFailed" => {
            "El campo de entrada no pudo recibir este hilo; inténtalo más tarde"
        }
        "thread.list" => "Hilos",
        "thread.listAria" => "Hilos de revisión, {count} en total",
        "thread.loadFailed" => "No se pudieron leer los hilos de {forge}: {message}",
        "thread.next" => "Ir al siguiente hilo sin resolver",
        "thread.none" => "Ningún hilo coincide con este filtro",
        "thread.onCommit" => "en {commit}",
        "thread.openAll" => "Ver en {forge}",
        "thread.openOnHost" => "Ver en {forge}",
        "thread.originalFailed" => "No se pudo leer el archivo de ese commit: {message}",
        "thread.originalLoading" => "Leyendo el archivo de ese commit…",
        "thread.originally" => "Originalmente {range}",
        "thread.outdatedSection" => {
            "{count} hilos desactualizados: commits posteriores cambiaron su código"
        }
        "thread.outdatedTag" => "Desactualizado",
        "thread.replies" => "{count} respuestas",
        "thread.reply" => "Responder",
        "thread.replyActions" => "Opciones de respuesta",
        "thread.replyPlaceholder" => "Responder…",
        "thread.resolve" => "Resolver hilo",
        "thread.resolvedRow" => "Hilo resuelto · {author}",
        "thread.save" => "Guardar",
        "thread.saving" => "Guardando…",
        "thread.treeCount" => "{count} hilos sin resolver",
        "thread.truncated" => "Hay demasiados hilos; se muestran los primeros {count}",
        "thread.unresolve" => "Reabrir hilo",
        "thread.unresolvedAria" => "{name} tiene {count} hilos sin resolver; ir al siguiente",
        "thread.unresolvedCount" => "{count} sin resolver",
        "thread.unwrap" => "No ajustar líneas",
        "thread.viewOriginal" => "Ver el archivo en ese commit",
        "thread.wrap" => "Ajustar líneas",
        "thread.writeFailed" => "{forge} no aplicó el cambio: {message}",
        "thread.writeStale" => {
            "El {noun} tiene nuevos commits. Los hilos se vuelven a leer en el nuevo head; revísalos y reintenta."
        }
        "thread.writeUnknown" => {
            "No se pudo confirmar si {forge} aplicó el cambio. Se están volviendo a leer los hilos; revísalos antes de reintentar."
        }
        "thread.writeUnsupported" => "Este servicio no admite cambiar hilos desde aquí.",
        "time.days" => "hace {n} d",
        "time.finished" => "{state} · {time}",
        "time.hours" => "hace {n} h",
        "time.minutes" => "hace {n} min",
        "time.months" => "hace {n} meses",
        "time.now" => "ahora mismo",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}min",
        "time.short.months" => "{n}mo",
        "time.short.now" => "ahora",
        "time.short.years" => "{n}y",
        "time.years" => "hace {n} años",
        "toast.actionUnknown" => {
            "No se pudo confirmar si la acción sobre {name} se aplicó. Compruébalo en el navegador antes de volver a intentarlo."
        }
        "toast.archiveCleanupFailed" => {
            "Archivado; no se pudo eliminar el árbol de trabajo. La rama se conserva. Revisa el árbol de trabajo."
        }
        "toast.archiveCleanupScheduled" => "Archivado; se eliminará el árbol de trabajo",
        "toast.branchUpdateFailed" => "No se pudo actualizar la rama: {message}",
        "toast.branchUpdateStale" => "{name} tiene nuevos commits. Revísalos antes de actualizar.",
        "toast.branchUpdated" => "Se empezó a actualizar la rama de {name}",
        "toast.branchesFailed" => "No se pudieron leer las ramas",
        "toast.copied" => "Enlace copiado",
        "toast.copyFailed" => "Copia fallida",
        "toast.expandFailed" => "No se pudieron mostrar las líneas sin cambios: {message}",
        "toast.expandStale" => {
            "El archivo cambió después de leer sus cambios; actualiza antes de expandir"
        }
        "toast.leaveFailed" => "No se pudo cambiar al directorio del proyecto; inténtalo de nuevo",
        "toast.markReadyFailed" => "No se pudo marcar como lista: {message}",
        "toast.markedReady" => "{name} está lista para revisión",
        "toast.mergeFailed" => "No se pudo fusionar: {message}",
        "toast.mergeStale" => "{name} tiene nuevos commits; revísalos antes de fusionar",
        "toast.merged" => "Se fusionó {name}",
        "toast.pathCopied" => "Ruta copiada",
        "toast.promptFailed" => "No se pudo enviar el mensaje",
        "toast.prompted" => "Enviado: {text}",
        "toast.refreshFailed" => "No se pudo actualizar",
        "toast.removeFailed" => "No se pudo quitar",
        "toast.removed" => "Se quitó {name} de esta sesión",
        "toast.rerunFailed" => "No se pudieron repetir las comprobaciones: {message}",
        "toast.rerunRequested" => "Se pidió repetir las comprobaciones de {name}",
        "toast.rerunStale" => {
            "{name} tiene nuevos commits. Revisa las comprobaciones del nuevo commit antes de repetirlas."
        }
        "toast.restoreFailed" => "No se pudo restaurar el árbol de trabajo: {message}",
        "toast.restored" => "Árbol de trabajo restaurado",
        "toast.reviewRequestFailed" => "No se pudo pedir la revisión: {message}",
        "toast.reviewRequested" => "Se pidió a {login} revisar {name}",
        "toast.undo" => "Deshacer",
        "toast.undoFailed" => "No se pudo deshacer",
        "toast.worktreeFailed" => "No se pudo cambiar la opción del árbol de trabajo",
        "toast.worktreeStarted" => "Esta sesión ya empezó y no puede pasar a un árbol de trabajo",
        "viewed.aria" => "Marcar {name} como revisado",
        "viewed.changed" => "Cambió tras revisarlo",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Todos sus archivos están revisados",
        "viewed.hint" => "Pulsa V para cambiar el archivo actual",
        "viewed.hintHost" => "Se guarda en {forge} · Pulsa V para cambiar el archivo actual",
        "viewed.label" => "Revisado",
        "viewed.progress" => "{viewed} / {total} revisados",
        "viewed.progressAria" => "Archivos revisados",
        "viewed.readFailed" => {
            "No se pudo leer de {forge} qué archivos se revisaron, así que no se pueden marcar: {message}"
        }
        "viewed.saveFailed" => "No se pudo guardar el estado de revisión",
        "viewed.saving" => "Guardando en {forge}…",
        "viewed.syncFailed" => "No se pudo guardar la marca de revisión en {forge}: {message}",
        "viewed.syncStale" => {
            "El {noun} tiene nuevos commits y la marca de revisión no se guardó. Actualiza y vuelve a marcar el archivo."
        }
        "viewed.syncUnknown" => {
            "No se pudo confirmar que la marca de revisión se guardara: {message}. Actualiza para ver su estado real."
        }
        "viewed.unavailable" => "No se pudo leer de {forge} qué archivos se revisaron",
        "worktree.base" => "Desde {branch}",
        "worktree.baseHead" => "Desde el HEAD actual",
        "worktree.blocked.outside-writable-root" => {
            "Los datos Git están fuera de los directorios con permiso de escritura, como cuando el espacio ya es un árbol de trabajo; aún no se puede usar otro árbol"
        }
        "worktree.blocked.read-only" => {
            "Una sesión de solo lectura no puede usar un árbol de trabajo"
        }
        "worktree.currentBranch" => "Actual",
        "worktree.currentBranchTip" => "Rama actual: {branch}",
        "worktree.detachedTip" => "Sin rama activa · {commit}",
        "worktree.hint" => {
            "Ejecuta esta sesión en su propio árbol de trabajo: al enviar se crea una rama desde la elegida, sin que los cambios ni los commits afecten al directorio del proyecto"
        }
        "worktree.label" => "Nuevo árbol de trabajo",
        "worktree.name.add" => "Poner nombre a la rama nueva…",
        "worktree.name.auto" => "Generado",
        "worktree.name.label" => "Nombre de la rama nueva",
        "worktree.namedTip" => "Rama nueva {name} desde {branch}",
        "worktree.namedTipHead" => "Rama nueva {name} desde el HEAD actual",
        "worktree.pinned" => "Rama actual y ramas predeterminadas remotas",
        "worktree.remoteDefault" => "Predeterminada remota",
        "worktree.remoteGroup" => "Remoto · {remote}",
        _ => return None,
    })
}

fn fr(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "{count} autres annotations de ce fichier ne sont pas affichées",
        "annotation.outdated" => "Annotations sur une modification antérieure · {count}",
        "branch.behind" => "En retard sur {base}",
        "branch.changed" => "De nouveaux commits sont arrivés. Vérifiez-les, puis rouvrez ce menu.",
        "branch.confirm" => "Confirmer la mise à jour",
        "branch.linked" => "Arbre de travail : {path}",
        "branch.method.merge" => "Mettre à jour par commit de fusion",
        "branch.method.rebase" => "Mettre à jour par rebase",
        "branch.missing" => "Arbre de travail indisponible : {path}",
        "branch.note.merge" => "Ajoute un commit de fusion à la branche",
        "branch.note.rebase" => "Rebase les commits de la branche sur {base} et les réécrit",
        "branch.project" => "Dossier du projet : {path}",
        "branch.update" => "Mettre à jour la branche",
        "branch.updateTitle" => "Mettre à jour {head} avec les nouveaux commits de {base}",
        "branch.worktree" => "Arbre de travail (depuis {base}) : {path}",
        "branchName.at" => "Une branche ne peut pas s’appeler « @ »",
        "branchName.at-brace" => "Un nom de branche ne peut pas contenir « @{ »",
        "branchName.character" => "Un nom de branche ne peut pas contenir ~ ^ : ? * [ ni \\",
        "branchName.dot-segment" => {
            "Aucune partie entre barres obliques ne peut commencer par « . »"
        }
        "branchName.double-dot" => "Un nom de branche ne peut pas contenir « .. »",
        "branchName.double-slash" => "Un nom de branche ne peut pas contenir « // »",
        "branchName.empty" => "Saisissez un nom de branche",
        "branchName.exists" => "Une branche nommée {name} existe déjà",
        "branchName.invalid" => "Git refuse ce nom de branche",
        "branchName.leading-dash" => "Un nom de branche ne peut pas commencer par « - »",
        "branchName.leading-slash" => "Un nom de branche ne peut pas commencer par « / »",
        "branchName.lock-segment" => {
            "Aucune partie entre barres obliques ne peut finir par « .lock »"
        }
        "branchName.space" => "Un nom de branche ne peut pas contenir d’espaces",
        "branchName.trailing-dot" => "Un nom de branche ne peut pas finir par « . »",
        "branchName.trailing-slash" => "Un nom de branche ne peut pas finir par « / »",
        "change.actions" => "Actions pour {name}",
        "change.check.queued" => "En file d'attente",
        "change.check.running" => "En cours",
        "change.checks.cancelled" => "{count} annulées",
        "change.checks.failed" => "{count} échouées",
        "change.checks.loadFailed" => "Impossible de charger les autres vérifications : {message}",
        "change.checks.loading" => "Chargement des autres vérifications",
        "change.checks.other" => "{count} autres",
        "change.checks.passed" => "{count} réussies",
        "change.checks.retry" => "Réessayer le chargement",
        "change.checks.running" => "{count} en cours",
        "change.checks.truncated" => "{count} vérifications chargées ; d’autres sont disponibles",
        "change.ci.cancelled" => "{count} vérifications annulées",
        "change.ci.failed" => "{count} vérifications échouées",
        "change.ci.failedUnlisted" => "Échec des vérifications",
        "change.ci.none" => "Aucune vérification",
        "change.ci.passed" => "Vérifications réussies",
        "change.ci.running" => "Vérifications en cours",
        "change.collapse" => "Réduire {name}",
        "change.copy" => "Copier le lien de la demande",
        "change.expand" => "Développer {name}",
        "change.failure.notFound" => "La demande n’existe pas ou n’est pas accessible",
        "change.failure.rateLimited" => {
            "L’hébergeur de code limite les requêtes ; nouvel essai sous peu"
        }
        "change.failure.unauthenticated" => "Connectez-vous pour voir son état",
        "change.failure.unavailable" => "Impossible de lire l’état de la demande",
        "change.flag.changesRequested" => "Modifications demandées",
        "change.flag.conflicting" => "Conflits",
        "change.flag.draft" => "Brouillon",
        "change.markReady" => "Prête pour la revue",
        "change.merge" => "Fusionner",
        "change.merge.conflicting" => "Conflits avec {base}",
        "change.merge.mergeable" => "Aucun conflit",
        "change.merge.unknown" => "Recherche de conflits",
        "change.mergeChanged" => {
            "De nouveaux commits sont arrivés. Vérifiez-les avant de rouvrir le menu de fusion"
        }
        "change.mergeConfirm" => "Confirmer la fusion",
        "change.mergeMethod.merge" => "Créer un commit de fusion",
        "change.mergeMethod.rebase" => "Rebaser et fusionner",
        "change.mergeMethod.squash" => "Fusionner par squash",
        "change.mergeNote.merge" => "Conserver tous les commits et ajouter un commit de fusion",
        "change.mergeNote.rebase" => "Rejouer chaque commit sur {base}",
        "change.mergeNote.squash" => "Regrouper tous les commits en un seul",
        "change.mergeTitle" => "Fusionner {name} dans {base}",
        "change.mergedTo" => "Fusionnée dans {base}",
        "change.number" => "#{number}",
        "change.remove" => "Retirer de cette session",
        "change.review.approved" => "Approuvée",
        "change.review.changesRequested" => "Modifications demandées",
        "change.review.none" => "Aucune revue demandée",
        "change.review.required" => "Revue requise",
        "change.row.changes" => "Modifications",
        "change.row.checks" => "Vérifications",
        "change.row.merge" => "Fusionner",
        "change.row.review" => "Revue",
        "change.state.blocked" => "Intervention requise",
        "change.state.closed" => "Fermée",
        "change.state.draft" => "Brouillon",
        "change.state.merged" => "Fusionnée",
        "change.state.open" => "Ouverte",
        "change.state.unknown" => "Inconnue",
        "change.stateAria" => "État de la demande : {state}",
        "change.threads" => "{count} discussions non résolues",
        "change.unserved" => {
            "L’état des demandes n’est pas encore pris en charge pour cet hébergeur de code"
        }
        "change.view" => "Ouvrir dans le navigateur",
        "change.viewChanges" => "Voir les modifications",
        "change.viewChangesAria" => {
            "Voir les modifications de {name} : {added} lignes ajoutées et {deleted} supprimées"
        }
        "changes.local.actions" => "Actions sur les modifications locales",
        "changes.local.create" => "Créer une demande de modification",
        "changes.local.prompt" => {
            "Créez une demande de modification pour les changements de cette session"
        }
        "changes.local.summary" => "Modifications locales · {count} fichiers",
        "changes.local.title" => "Modifications locales",
        "changes.local.viewAria" => {
            "Modifications locales · {count} fichiers, {added} lignes ajoutées et {deleted} supprimées"
        }
        "checkout.detached" => "Aucune branche active",
        "checkout.failed" => "Impossible de lire les informations Git",
        "checkout.none" => "Ce dossier n’est pas un dépôt Git",
        "checkout.project" => "Dossier du projet",
        "checkout.projectActions" => "Actions sur le dossier du projet",
        "checkout.restore" => "Restaurer",
        "checkout.worktree" => "Arbre de travail",
        "checkout.worktreeActions" => "Actions sur le dossier du worktree",
        "checkout.worktreeFrom" => "Arbre de travail · depuis {base}",
        "checks.allPassed" => "Les {count} vérifications ont réussi",
        "checks.group.cancelled" => "Annulées",
        "checks.group.failed" => "En échec",
        "checks.group.other" => "Ignorées et autres",
        "checks.group.passed" => "Réussies",
        "checks.group.running" => "En cours",
        "checks.rerunFailed" => "Relancer les échecs",
        "checks.showQuiet" => "Afficher {count} de plus (réussies, ignorées)",
        "commits.all" => "Tous les commits",
        "commits.aria" => "Commits affichés : {commits}",
        "commits.count" => "{count} commits",
        "commits.failed" => "Impossible de charger les commits",
        "commits.loading" => "Chargement des commits…",
        "commits.missing" => "Les commits sélectionnés ne sont plus inclus",
        "commits.notLinear" => "Ces commits ne sont pas sur une même ligne d’historique",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Maintenez Maj pour sélectionner des commits consécutifs",
        "commits.showAll" => "Afficher tous les commits",
        "commits.truncatedNewest" => "Seuls les {count} commits les plus récents sont listés",
        "commits.truncatedOldest" => "Seuls les {count} commits les plus anciens sont listés",
        "connection.detail" => {
            "Les informations Git et des demandes de modification peuvent être obsolètes"
        }
        "connection.title" => "Les mises à jour de l’état sont arrêtées",
        "creation.base" => "Depuis",
        "creation.branch" => "Branche",
        "creation.cancel" => "Annuler",
        "creation.checkout" => "Extraire les fichiers",
        "creation.details" => "Plus de détails",
        "creation.error" => "Raison",
        "creation.failed" => "Impossible de créer l’arbre de travail",
        "creation.fetch" => "Récupérer {branch}",
        "creation.head" => "HEAD actuel",
        "creation.prepare" => "Créer la branche",
        "creation.rename" => "Renommer",
        "creation.retry" => "Réessayer",
        "creation.skip" => "Continuer sans arbre de travail",
        "creation.stopped" => "Création de l’arbre de travail arrêtée",
        "creation.title" => "Création de l’arbre de travail",
        "creation.useFetched" => "Utiliser la dernière version récupérée",
        "creation.waiting" => "Le message sera envoyé après la création de l’arbre de travail",
        "diff.allFiles" => "Les {count} fichiers",
        "diff.allFilesLoading" => "Tous les fichiers",
        "diff.badgeUncommitted" => "Non commité",
        "diff.base.aria" => "Branche de base : {base}",
        "diff.base.automatic" => "Par défaut",
        "diff.base.empty" => "Aucune branche correspondante",
        "diff.base.loading" => "Lecture des branches…",
        "diff.base.local" => "Branches locales",
        "diff.base.note" => {
            "Comparaison avec la base de fusion de HEAD et de la branche choisie, modifications non commitées incluses"
        }
        "diff.base.remote" => "Branches distantes",
        "diff.base.search" => "Rechercher des branches",
        "diff.base.uncommitted" => "Modifications non commitées incluses",
        "diff.base.worktree" => "Départ de l’arbre de travail",
        "diff.baseMissing" => {
            "La branche de base {base} est introuvable ; elle a peut-être été supprimée"
        }
        "diff.baseUnrelated" => "{base} n’a aucun historique commun avec HEAD",
        "diff.binary" => "Fichier binaire ; ses modifications ne peuvent pas être affichées",
        "diff.binaryLabel" => "Binaire",
        "diff.collapseAll" => "Réduire tous les fichiers",
        "diff.copyPath" => "Copier le chemin",
        "diff.deletedFile" => "Supprimé",
        "diff.empty" => "Aucune modification",
        "diff.error" => "Impossible de lire les modifications",
        "diff.expandAll" => "Développer tous les fichiers",
        "diff.expandDown" => "Afficher {count} lignes vers le bas",
        "diff.expandUp" => "Afficher {count} lignes vers le haut",
        "diff.fileTooLarge" => "Ce fichier est trop volumineux pour être affiché",
        "diff.fileTree" => "Arborescence des fichiers",
        "diff.filterConfigFailed" => {
            "Impossible de lire toute la configuration des filtres Git. Aucune comparaison effectuée. Vérifiez la configuration Git et la limite de sortie, puis réessayez."
        }
        "diff.filterFiles" => "Filtrer les fichiers…",
        "diff.hideFileTree" => "Masquer l’arborescence",
        "diff.largeCollapsed" => "Fichier volumineux : {count} lignes modifiées réduites",
        "diff.loading" => "Lecture des modifications…",
        "diff.moreActions" => "Autres actions pour {name}",
        "diff.moreOptions" => "Plus d’options d’affichage",
        "diff.moveFileTreeRight" => "Déplacer l’arborescence à droite",
        "diff.newFile" => "Nouveau fichier",
        "diff.noForkPoint" => {
            "Le point de divergence de cette branche est introuvable ; choisissez une branche de base ou une autre portée"
        }
        "diff.noMatchingFiles" => "Aucun fichier correspondant",
        "diff.nowrap" => "Ne pas replier les lignes longues",
        "diff.omitted" => "{count} autres fichiers non suivis ne sont pas affichés",
        "diff.openFileInBrowser" => "Voir le fichier dans le navigateur",
        "diff.openFileInSidebar" => "Ouvrir le fichier entier dans la barre latérale",
        "diff.refresh" => "Actualiser les modifications",
        "diff.renamed" => "Renommé depuis {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Redimensionner l’arborescence",
        "diff.scope.branch" => "Branche",
        "diff.scope.staged" => "Indexé",
        "diff.scope.uncommitted" => "Non commité",
        "diff.scope.unstaged" => "Non indexé",
        "diff.scopeNote.staged" => "Comparaison de l’index avec HEAD",
        "diff.scopeNote.uncommitted" => "Comparaison avec HEAD, fichiers non suivis inclus",
        "diff.scopeNote.unstaged" => "Comparaison avec l’index, fichiers non suivis inclus",
        "diff.showFileTreeLeft" => "Afficher l’arborescence à gauche",
        "diff.split" => "Afficher côte à côte",
        "diff.splitAria" => "Côte à côte",
        "diff.stale" => {
            "La branche locale contient {count} commits non envoyés ; les modifications de la demande sont affichées"
        }
        "diff.tab" => "Modifications",
        "diff.tabNumbered" => "Modifications de #{number}",
        "diff.tooLarge" => "Ces modifications sont trop volumineuses pour être affichées ici",
        "diff.unchanged" => "{count} lignes inchangées",
        "diff.unchangedRest" => "Lignes inchangées restantes",
        "diff.unified" => "Afficher sur une colonne",
        "diff.useAutomaticBase" => "Utiliser la branche de base par défaut",
        "diff.viewInBrowser" => "Voir dans le navigateur",
        "diff.wrap" => "Replier les lignes longues",
        "diff.wrapAria" => "Activer le retour à la ligne",
        "duration.hours" => "{hours} h {minutes} min",
        "duration.minutes" => "{minutes} min {seconds} s",
        "duration.seconds" => "{seconds}s",
        "filterLens.aria" => "Lentille de filtre",
        "filterLens.chosenAria" => "Lentille de filtre : {lens}",
        "filterLens.clear" => "Retirer la lentille",
        "filterLens.failed" => "La lentille « {lens} » n’a pas abouti : {message}",
        "filterLens.folded" => "{count} modifications sans rapport avec « {lens} » repliées",
        "filterLens.heading" => "Lentilles de filtre",
        "filterLens.interrupted" => "La lentille « {lens} » s’est interrompue avant de finir",
        "filterLens.label" => "Lentille",
        "filterLens.none" => "Aucune lentille",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "La lentille « {lens} » a été retirée",
        "filterLens.stale" => {
            "Les modifications ont été relues ; actualisez pour les filtrer par « {lens} »"
        }
        "filterLens.unfold" => "Afficher",
        "fold.less" => "Afficher moins",
        "fold.more" => "Afficher {count} de plus",
        "fold.name" => "{label} (demandes de modification)",
        "header.attention" => {
            "Les demandes de modification de cette session nécessitent une intervention"
        }
        "issues.aria" => "Ouvrir le ticket {label} : {title}",
        "issues.label" => "Tickets liés",
        "issues.more" => " et d’autres",
        "issues.separator" => ", ",
        "lens.all" => "Tous",
        "lens.aria" => "Couche de revue",
        "lens.empty" => "Aucun fichier à afficher",
        "lens.implementation" => "Implémentation",
        "lens.interface" => "Interface",
        "lens.menuAria" => "Couche de revue : {lens}",
        "lens.test" => "Tests",
        "lens.testHidden" => "Les fichiers de test sont masqués",
        "list.more" => "{count} demandes de changement supplémentaires",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "Dans son propre arbre de travail",
        "missing.kept" => {
            "L’arbre de la branche {branch} peut être restauré à son emplacement initial. Les modifications non commitées avant sa suppression ne peuvent pas être récupérées"
        }
        "missing.leave" => "Continuer dans le projet",
        "missing.recreated" => {
            "La branche {branch} a aussi été supprimée. Elle sera recréée depuis le commit initial de l’arbre, sans les commits ultérieurs ni les modifications non commitées"
        }
        "missing.restore" => "Restaurer l’arbre de travail",
        "missing.title" => "L’arbre de travail est indisponible",
        "missing.unknown" => {
            "La restauration est incomplète et la branche {branch} ne peut pas être inspectée. Corrigez l’erreur puis réessayez, ou continuez dans le projet"
        }
        "missing.waiting" => {
            "Le message sera envoyé après la restauration de l’arbre ou la poursuite dans le projet"
        }
        "nameDialog.auto" => "Utiliser un nom généré",
        "nameDialog.cancel" => "Annuler",
        "nameDialog.close" => "Fermer",
        "nameDialog.confirm" => "Enregistrer",
        "nameDialog.field" => "Nom de la branche",
        "nameDialog.hint" => {
            "Le premier message crée cette branche depuis {branch} ; le répertoire de l’arbre de travail prend son nom"
        }
        "nameDialog.hintHead" => {
            "Le premier message crée cette branche depuis le HEAD actuel ; le répertoire de l’arbre de travail prend son nom"
        }
        "nameDialog.prefixOnly" => "Saisissez un nom après le préfixe",
        "nameDialog.retry" => "Réessayer",
        "nameDialog.retryTitle" => "Renommer la branche",
        "nameDialog.title" => "Nommer la nouvelle branche",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Voir la raison",
        "restoration.prepare" => "Préparer l’arbre de travail",
        "restoration.title" => "Restauration de l’arbre de travail",
        "retry" => "Réessayer",
        "review.addComment" => "Ajouter un commentaire",
        "review.addToInput" => "Ajouter au champ de saisie",
        "review.approve" => "Approuver",
        "review.browserDraft" => "Brouillon du navigateur",
        "review.browserDrafts" => {
            "{count} brouillons de commentaires sont enregistrés uniquement dans ce navigateur, pas dans votre revue {forge} en attente. Ajoutez-les à la revue ou supprimez-les d’abord."
        }
        "review.cancel" => "Annuler",
        "review.close" => "Fermer",
        "review.comment" => "Laisser un commentaire…",
        "review.commentOnly" => "Commenter",
        "review.confirmRetry" => "Vérifié ; autoriser un nouvel envoi",
        "review.decisionsLimited" => {
            "{forge} vous permet de commenter cette {noun}, mais pas de l’approuver ni de demander des modifications."
        }
        "review.discard" => "Abandonner la revue",
        "review.discardConfirm" => {
            "Abandonner votre revue en attente et ses {count} commentaires ? Cette action est irréversible."
        }
        "review.discarded" => "Revue abandonnée",
        "review.discarding" => "Abandon…",
        "review.done" => "Terminé",
        "review.drafts" => "Commentaires en attente ({count})",
        "review.edit" => "Modifier",
        "review.failed" => "Échec de l’envoi : {message}",
        "review.hostActions" => "Options de commentaire {forge}",
        "review.inputFailed" => "Impossible d’ajouter la référence. Réessayez plus tard.",
        "review.loadFailed" => {
            "Impossible de lire les brouillons. Vérifiez le stockage du navigateur."
        }
        "review.outdated" => "Code mis à jour",
        "review.pending" => "En attente",
        "review.publish" => "Publier un commentaire seul",
        "review.published" => "Publié sur {forge}",
        "review.publishing" => "Publication…",
        "review.queue" => "Ajouter à la revue",
        "review.quoted" => "Ajouté au champ de saisie",
        "review.range" => "Commenter {range}",
        "review.recheck" => "Voir sur {forge}",
        "review.recordActions" => "Actions du commentaire sur {range}",
        "review.recordRemoved" => "Retiré",
        "review.remove" => "Supprimer",
        "review.removeRecord" => "Retirer",
        "review.requestChanges" => "Demander des modifications",
        "review.saveFailed" => {
            "Impossible d’enregistrer le brouillon. Vérifiez le stockage du navigateur."
        }
        "review.selectLine" => "Sélectionner la ligne {line}",
        "review.stale" => {
            "La {noun} contient de nouveaux commits. Actualisez et sélectionnez à nouveau les lignes."
        }
        "review.startReview" => "Commencer la revue",
        "review.submit" => "Envoyer la revue",
        "review.submitted" => "Revue envoyée",
        "review.submitting" => "Envoi…",
        "review.summary" => "Résumé de la revue…",
        "review.summaryRequired" => {
            "Saisissez un résumé de la revue pour demander des modifications."
        }
        "review.unknown" => {
            "Le résultat de l’envoi est inconnu. Vérifiez {forge} avant de republier."
        }
        "review.unsupported" => "Ce service ne prend pas en charge l’envoi de revues.",
        "reviewPage.addToChat" => "Ajouter à la discussion",
        "reviewPage.addToChatFailed" => "Impossible d'ajouter à la discussion",
        "reviewPage.addedToChat" => "Ajouté à la discussion",
        "reviewPage.back" => "Retour à la liste",
        "reviewPage.chat.headline" => "Revoir {name}",
        "reviewPage.chat.mismatch" => {
            "L'espace de travail n'est pas une copie de {repository} ; l'Agent ne peut donc pas lire le code de cette demande de modification."
        }
        "reviewPage.chat.new" => "Nouvelle conversation",
        "reviewPage.chat.openMain" => "Ouvrir dans la vue principale",
        "reviewPage.chat.prompt.checks" => "Expliquer les vérifications en échec",
        "reviewPage.chat.prompt.review" => "Revoir cette demande de modification",
        "reviewPage.chat.prompt.test" => "Extraire et lancer les tests associés",
        "reviewPage.chat.reference" => "Demande de modification {name} : {title}\\n{url}",
        "reviewPage.chat.stageFailed" => {
            "Impossible de lier la demande de modification à la conversation"
        }
        "reviewPage.chat.unavailable" => "Conversation indisponible",
        "reviewPage.chat.workspaceFailed" => {
            "Impossible d'ouvrir cet espace de travail : {message}"
        }
        "reviewPage.chatQuotes" => "{count} citations à envoyer",
        "reviewPage.copyTitle" => "Copier le titre",
        "reviewPage.countAria" => "{count} demandes de modification attendent votre revue",
        "reviewPage.created" => "Créée {time}",
        "reviewPage.description" => "Description",
        "reviewPage.descriptionEmpty" => "Aucune description",
        "reviewPage.descriptionFailed" => "Impossible de lire la description : {message}",
        "reviewPage.empty.search" => "Aucune demande de modification correspondante",
        "reviewPage.empty.section" => "Aucune demande de modification",
        "reviewPage.filter" => "Filtrer",
        "reviewPage.filter.allRepositories" => "Tous les dépôts",
        "reviewPage.filter.back" => "Retour",
        "reviewPage.filter.compact" => "Compact",
        "reviewPage.filter.detailed" => "Détaillé",
        "reviewPage.filter.directOnly" => "Uniquement les demandes qui me sont adressées",
        "reviewPage.filter.repository" => "Dépôt",
        "reviewPage.filter.requests" => "Demandes de revue",
        "reviewPage.filter.teamRequests" => "Inclure les demandes aux équipes",
        "reviewPage.filter.view" => "Affichage",
        "reviewPage.hideList" => "Masquer la liste",
        "reviewPage.hint.approved" => "Approuvée",
        "reviewPage.hint.approvedByYou" => "Vous avez approuvé",
        "reviewPage.hint.changesRequested" => "Modifications demandées",
        "reviewPage.hint.rerequested" => "Vous avez demandé des modifications · Revue redemandée",
        "reviewPage.hint.team" => "Équipe {team}",
        "reviewPage.issuesMore" => "et {count} autres",
        "reviewPage.issuesMoreTruncated" => "et {count}+ autres",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "Toutes les étiquettes : {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "Impossible de lire la liste de {host} : {message}",
        "reviewPage.loadFailed" => "Impossible de lire la demande de modification",
        "reviewPage.loading" => "Lecture des listes",
        "reviewPage.markdown.code" => "Code",
        "reviewPage.markdown.copied" => "Copié",
        "reviewPage.markdown.copy" => "Copier",
        "reviewPage.markdown.footnotes" => "Notes de bas de page",
        "reviewPage.markdown.unwrap" => "Ne pas renvoyer à la ligne",
        "reviewPage.markdown.wrap" => "Renvoyer à la ligne",
        "reviewPage.more" => "Plus d'actions",
        "reviewPage.noHosts" => "Aucun hébergeur de code ne liste de demandes de modification",
        "reviewPage.noHostsHint" => {
            "Activez le composant GitHub pour lister les demandes de modification qui attendent votre revue, que vous avez créées et qui vous concernent."
        }
        "reviewPage.notFound" => {
            "La demande de modification n'existe pas ou vous n'y avez pas accès"
        }
        "reviewPage.openUrl" => "Ouvrir {url}",
        "reviewPage.panel" => "Revue de code",
        "reviewPage.quoteToChat" => "Citer dans la discussion",
        "reviewPage.refresh" => "Actualiser l’état",
        "reviewPage.requestReview" => "Demander une revue",
        "reviewPage.search" => "Rechercher ou coller un lien de demande de modification",
        "reviewPage.section.authored" => "Créées par moi",
        "reviewPage.section.involved" => "Me concernent",
        "reviewPage.section.reviewRequested" => "Revue demandée",
        "reviewPage.select" => "Sélectionnez une demande de modification",
        "reviewPage.selectHint" => {
            "Choisissez-en une dans la liste ou collez un lien de demande de modification dans la recherche."
        }
        "reviewPage.showAll" => "Afficher les {count}",
        "reviewPage.showList" => "Afficher la liste",
        "reviewPage.signIn" => "Connectez-vous à {host} pour lister vos demandes de modification",
        "reviewPage.status" => "État",
        "reviewPage.streamFailed" => "La connexion de la liste a pris fin",
        "reviewPage.tab.changes" => "Modifications",
        "reviewPage.tab.chat" => "Discussion",
        "reviewPage.tab.summary" => "Résumé",
        "reviewPage.tabs" => "Détails de la demande de modification",
        "reviewPage.title" => "Revue de code",
        "reviewPage.truncated" => "{count} autres non listées",
        "reviewPage.unrecognized" => "DSH ne reconnaît pas l'hôte de ce lien",
        "reviewPage.unrecognizedHint" => {
            "Seuls les hôtes servis par un composant d'hébergement de code activé s'ouvrent ici."
        }
        "reviewPage.updated" => "Mise à jour {time}",
        "reviewers.approved" => "Approuvé",
        "reviewers.bot" => "Bot",
        "reviewers.changesRequested" => "Modifications demandées",
        "reviewers.codeOwner" => "Propriétaire du code",
        "reviewers.commented" => "A commenté",
        "reviewers.dismissed" => "Écartée",
        "reviewers.empty" => "Aucune personne ne correspond",
        "reviewers.loadFailed" => "Impossible de lister les personnes",
        "reviewers.loading" => "Chargement des personnes",
        "reviewers.none" => "Aucun relecteur pour l’instant",
        "reviewers.older" => "Avant le dernier commit",
        "reviewers.pending" => "En attente",
        "reviewers.requestMore" => "Demander une revue à quelqu’un d’autre…",
        "reviewers.rerequestAria" => "Redemander une revue à {login}",
        "reviewers.search" => "Rechercher des personnes",
        "reviewers.suggested" => "Suggéré",
        "reviewers.team" => "Équipe",
        "reviewers.truncated" => {
            "Tous les relecteurs ne sont pas affichés ; ouvrez la demande pour les voir"
        }
        "settings.readOnly" => "Ce déploiement enregistre les paramètres en lecture seule.",
        "settings.retainOnArchive.description" => {
            "Activé, l’archivage d’une session conserve l’arbre de travail qu’elle a créé ; désactivé, un arbre de travail propre et non référencé est supprimé, la branche et ses commits restant conservés."
        }
        "settings.retainOnArchive.title" => "Conserver les arbres de travail à l’archivage",
        "settings.save" => "Enregistrer",
        "settings.saveFailed" => {
            "Le déploiement n’a pas accepté ces valeurs ; elles ont été laissées pour correction."
        }
        "settings.saving" => "Enregistrement…",
        "settings.unavailable" => "Les paramètres de l’arbre de travail sont indisponibles.",
        "signin.copy" => "Copier la commande de connexion",
        "signin.copyShort" => "Copier",
        "signin.title" => "Connectez-vous à {host}",
        "signin.unavailable" => "Impossible de lire les demandes de modification sur {host}",
        "stream.failed" => "Impossible de charger le panneau des demandes de modification",
        "tab.title" => "Demandes de modification",
        "tests.hide" => "Masquer les fichiers de test",
        "tests.hideHint" => {
            "Masque les tests, instantanés, fichiers de langue, fichiers de verrouillage et fichiers générés"
        }
        "thread.author" => "Auteur",
        "thread.back" => "Retour aux modifications",
        "thread.bot" => "bot",
        "thread.close" => "Fermer la liste des fils",
        "thread.codeBlock" => "Bloc de code",
        "thread.collapse" => "Réduire",
        "thread.commentActions" => "Actions du commentaire de {author}",
        "thread.copied" => "Copié",
        "thread.copy" => "Copier",
        "thread.deleteConfirm" => "Supprimer ce commentaire ?",
        "thread.deleteLast" => {
            "Supprimer ce commentaire ? C’est le seul du fil, qui sera donc supprimé aussi."
        }
        "thread.deletedAuthor" => "Compte supprimé",
        "thread.deleting" => "Suppression…",
        "thread.editAria" => "Modifier le commentaire",
        "thread.elsewhereTag" => "Hors des commits choisis",
        "thread.empty" => "Aucun fil de revue pour le moment",
        "thread.expand" => "Développer",
        "thread.fileLevel" => "Fil du fichier",
        "thread.filter.all" => "Tous",
        "thread.filter.resolved" => "Résolus",
        "thread.filter.unresolved" => "Non résolus",
        "thread.filterAria" => "Filtrer les fils",
        "thread.footnotes" => "Notes de bas de page",
        "thread.hideOriginal" => "Masquer le fichier à ce commit",
        "thread.inputFailed" => {
            "Le champ de saisie n’a pas pu recevoir ce fil ; réessayez plus tard"
        }
        "thread.list" => "Fils",
        "thread.listAria" => "Fils de revue, {count} au total",
        "thread.loadFailed" => "Impossible de lire les fils {forge} : {message}",
        "thread.next" => "Aller au fil non résolu suivant",
        "thread.none" => "Aucun fil ne correspond à ce filtre",
        "thread.onCommit" => "sur {commit}",
        "thread.openAll" => "Voir sur {forge}",
        "thread.openOnHost" => "Voir sur {forge}",
        "thread.originalFailed" => "Impossible de lire le fichier à ce commit : {message}",
        "thread.originalLoading" => "Lecture du fichier à ce commit…",
        "thread.originally" => "À l’origine {range}",
        "thread.outdatedSection" => {
            "{count} fils obsolètes : des commits ultérieurs ont modifié leur code"
        }
        "thread.outdatedTag" => "Obsolète",
        "thread.replies" => "{count} réponses",
        "thread.reply" => "Répondre",
        "thread.replyActions" => "Options de réponse",
        "thread.replyPlaceholder" => "Répondre…",
        "thread.resolve" => "Résoudre le fil",
        "thread.resolvedRow" => "Fil résolu · {author}",
        "thread.save" => "Enregistrer",
        "thread.saving" => "Enregistrement…",
        "thread.treeCount" => "{count} fils non résolus",
        "thread.truncated" => "Trop de fils ; seuls les {count} premiers sont affichés",
        "thread.unresolve" => "Rouvrir le fil",
        "thread.unresolvedAria" => "{name} a {count} fils non résolus ; aller au suivant",
        "thread.unresolvedCount" => "{count} non résolus",
        "thread.unwrap" => "Désactiver le retour à la ligne",
        "thread.viewOriginal" => "Voir le fichier à ce commit",
        "thread.wrap" => "Activer le retour à la ligne",
        "thread.writeFailed" => "{forge} n’a pas appliqué la modification : {message}",
        "thread.writeStale" => {
            "La {noun} contient de nouveaux commits. Les fils sont relus au nouveau head ; vérifiez-les, puis réessayez."
        }
        "thread.writeUnknown" => {
            "Impossible de confirmer que {forge} a appliqué la modification. Les fils sont en cours de relecture ; vérifiez-les avant de réessayer."
        }
        "thread.writeUnsupported" => "Ce service ne permet pas de modifier les fils ici.",
        "time.days" => "il y a {n} j",
        "time.finished" => "{state} · {time}",
        "time.hours" => "il y a {n} h",
        "time.minutes" => "il y a {n} min",
        "time.months" => "il y a {n} mois",
        "time.now" => "à l’instant",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}min",
        "time.short.months" => "{n}mo",
        "time.short.now" => "maintenant",
        "time.short.years" => "{n}y",
        "time.years" => "il y a {n} ans",
        "toast.actionUnknown" => {
            "Impossible de confirmer si l’action sur {name} a pris effet. Vérifiez dans le navigateur avant de réessayer."
        }
        "toast.archiveCleanupFailed" => {
            "Archivé ; échec de la suppression de l’arbre de travail. La branche est conservée. Vérifiez l’arbre de travail."
        }
        "toast.archiveCleanupScheduled" => "Archivé ; l’arbre de travail sera supprimé",
        "toast.branchUpdateFailed" => "Impossible de mettre à jour la branche : {message}",
        "toast.branchUpdateStale" => {
            "{name} contient de nouveaux commits. Vérifiez-les avant la mise à jour."
        }
        "toast.branchUpdated" => "Mise à jour de la branche de {name} lancée",
        "toast.branchesFailed" => "Impossible de lire les branches",
        "toast.copied" => "Lien copié",
        "toast.copyFailed" => "Échec de la copie",
        "toast.expandFailed" => "Impossible d’afficher les lignes inchangées : {message}",
        "toast.expandStale" => {
            "Le fichier a changé depuis la lecture des modifications ; actualisez avant de développer"
        }
        "toast.leaveFailed" => "Impossible de passer au dossier du projet ; réessayez",
        "toast.markReadyFailed" => "Impossible de la marquer comme prête : {message}",
        "toast.markedReady" => "{name} est prête pour la revue",
        "toast.mergeFailed" => "Impossible de fusionner : {message}",
        "toast.mergeStale" => {
            "{name} contient de nouveaux commits ; vérifiez-les avant de fusionner"
        }
        "toast.merged" => "{name} a été fusionné",
        "toast.pathCopied" => "Chemin copié",
        "toast.promptFailed" => "Impossible d’envoyer le message",
        "toast.prompted" => "Envoyé : {text}",
        "toast.refreshFailed" => "Échec de l’actualisation",
        "toast.removeFailed" => "Impossible de retirer",
        "toast.removed" => "{name} a été retiré de cette session",
        "toast.rerunFailed" => "Impossible de relancer les vérifications : {message}",
        "toast.rerunRequested" => "Relance des vérifications de {name} demandée",
        "toast.rerunStale" => {
            "{name} contient de nouveaux commits. Consultez les vérifications du nouveau commit avant de relancer."
        }
        "toast.restoreFailed" => "Impossible de restaurer l’arbre de travail : {message}",
        "toast.restored" => "Arbre de travail restauré",
        "toast.reviewRequestFailed" => "Impossible de demander la revue : {message}",
        "toast.reviewRequested" => "Revue de {name} demandée à {login}",
        "toast.undo" => "Annuler",
        "toast.undoFailed" => "Impossible d’annuler",
        "toast.worktreeFailed" => "Impossible de modifier l’option de l’arbre de travail",
        "toast.worktreeStarted" => {
            "Cette session a déjà commencé et ne peut plus passer à un arbre de travail"
        }
        "viewed.aria" => "Marquer {name} comme vu",
        "viewed.changed" => "Modifié depuis la revue",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Tous ses fichiers sont vus",
        "viewed.hint" => "Appuyez sur V pour basculer le fichier actuel",
        "viewed.hintHost" => {
            "Enregistré sur {forge} · Appuyez sur V pour basculer le fichier actuel"
        }
        "viewed.label" => "Vu",
        "viewed.progress" => "{viewed} / {total} vus",
        "viewed.progressAria" => "Fichiers vus",
        "viewed.readFailed" => {
            "Impossible de lire l’état de revue sur {forge} ; les fichiers ne peuvent pas être marqués : {message}"
        }
        "viewed.saveFailed" => "Impossible d’enregistrer l’état de revue",
        "viewed.saving" => "Enregistrement sur {forge}…",
        "viewed.syncFailed" => {
            "Impossible d’enregistrer la marque de revue sur {forge} : {message}"
        }
        "viewed.syncStale" => {
            "La {noun} contient de nouveaux commits ; la marque de revue n’a pas été enregistrée. Actualisez et marquez à nouveau le fichier."
        }
        "viewed.syncUnknown" => {
            "Impossible de confirmer que la marque de revue a été enregistrée : {message}. Actualisez pour voir son état réel."
        }
        "viewed.unavailable" => "Impossible de lire l’état de revue sur {forge}",
        "worktree.base" => "Depuis {branch}",
        "worktree.baseHead" => "Depuis le HEAD actuel",
        "worktree.blocked.outside-writable-root" => {
            "Les données Git sont hors des dossiers accessibles en écriture, notamment lorsque l’espace est déjà un arbre de travail ; cette fonction n’est pas encore disponible"
        }
        "worktree.blocked.read-only" => {
            "Une session en lecture seule ne peut pas utiliser d’arbre de travail"
        }
        "worktree.currentBranch" => "Actuelle",
        "worktree.currentBranchTip" => "Branche actuelle : {branch}",
        "worktree.detachedTip" => "Aucune branche active · {commit}",
        "worktree.hint" => {
            "Exécutez cette session dans son propre arbre de travail : l’envoi crée une branche depuis celle choisie, sans que les modifications ou les commits affectent le dossier du projet"
        }
        "worktree.label" => "Nouvel arbre de travail",
        "worktree.name.add" => "Nommer la nouvelle branche…",
        "worktree.name.auto" => "Généré",
        "worktree.name.label" => "Nom de la nouvelle branche",
        "worktree.namedTip" => "Nouvelle branche {name} depuis {branch}",
        "worktree.namedTipHead" => "Nouvelle branche {name} depuis le HEAD actuel",
        "worktree.pinned" => "Branche actuelle et branches par défaut des dépôts distants",
        "worktree.remoteDefault" => "Par défaut distante",
        "worktree.remoteGroup" => "Distant · {remote}",
        _ => return None,
    })
}

fn de(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "{count} weitere Anmerkungen dieser Datei werden nicht angezeigt",
        "annotation.outdated" => "Anmerkungen zu einer früheren Änderung · {count}",
        "branch.behind" => "Hinter {base}",
        "branch.changed" => {
            "Neue Commits sind eingetroffen. Bitte prüfen und das Menü erneut öffnen."
        }
        "branch.confirm" => "Aktualisierung bestätigen",
        "branch.linked" => "Arbeitsbaum: {path}",
        "branch.method.merge" => "Mit Merge-Commit aktualisieren",
        "branch.method.rebase" => "Mit Rebase aktualisieren",
        "branch.missing" => "Arbeitsbaum nicht verfügbar: {path}",
        "branch.note.merge" => "Fügt dem Branch einen Merge-Commit hinzu",
        "branch.note.rebase" => "Rebased die Commits des Branches auf {base} und schreibt sie neu",
        "branch.project" => "Projektverzeichnis: {path}",
        "branch.update" => "Branch aktualisieren",
        "branch.updateTitle" => "{head} mit neuen Commits aus {base} aktualisieren",
        "branch.worktree" => "Arbeitsbaum (aus {base}): {path}",
        "branchName.at" => "Ein Branch darf nicht „@“ heißen",
        "branchName.at-brace" => "Branch-Namen dürfen „@{“ nicht enthalten",
        "branchName.character" => "Branch-Namen dürfen ~ ^ : ? * [ und \\ nicht enthalten",
        "branchName.dot-segment" => "Kein Teil zwischen Schrägstrichen darf mit „.“ beginnen",
        "branchName.double-dot" => "Branch-Namen dürfen „..“ nicht enthalten",
        "branchName.double-slash" => "Branch-Namen dürfen „//“ nicht enthalten",
        "branchName.empty" => "Branch-Namen eingeben",
        "branchName.exists" => "Ein Branch namens {name} existiert bereits",
        "branchName.invalid" => "Git akzeptiert diesen Branch-Namen nicht",
        "branchName.leading-dash" => "Branch-Namen dürfen nicht mit „-“ beginnen",
        "branchName.leading-slash" => "Branch-Namen dürfen nicht mit „/“ beginnen",
        "branchName.lock-segment" => "Kein Teil zwischen Schrägstrichen darf auf „.lock“ enden",
        "branchName.space" => "Branch-Namen dürfen keine Leerzeichen enthalten",
        "branchName.trailing-dot" => "Branch-Namen dürfen nicht auf „.“ enden",
        "branchName.trailing-slash" => "Branch-Namen dürfen nicht auf „/“ enden",
        "change.actions" => "Aktionen für {name}",
        "change.check.queued" => "In der Warteschlange",
        "change.check.running" => "Läuft",
        "change.checks.cancelled" => "{count} abgebrochen",
        "change.checks.failed" => "{count} fehlgeschlagen",
        "change.checks.loadFailed" => "Weitere Prüfungen konnten nicht geladen werden: {message}",
        "change.checks.loading" => "Weitere Prüfungen werden geladen",
        "change.checks.other" => "{count} weitere",
        "change.checks.passed" => "{count} bestanden",
        "change.checks.retry" => "Prüfungen erneut laden",
        "change.checks.running" => "{count} laufen",
        "change.checks.truncated" => "{count} Prüfungen geladen; weitere verfügbar",
        "change.ci.cancelled" => "{count} Prüfungen abgebrochen",
        "change.ci.failed" => "{count} Prüfungen fehlgeschlagen",
        "change.ci.failedUnlisted" => "Prüfungen fehlgeschlagen",
        "change.ci.none" => "Keine Prüfungen",
        "change.ci.passed" => "Prüfungen bestanden",
        "change.ci.running" => "Prüfungen laufen",
        "change.collapse" => "{name} einklappen",
        "change.copy" => "Link zur Änderungsanfrage kopieren",
        "change.expand" => "{name} aufklappen",
        "change.failure.notFound" => {
            "Die Änderungsanfrage existiert nicht oder ist nicht zugänglich"
        }
        "change.failure.rateLimited" => "Der Code-Host begrenzt Anfragen; neuer Versuch in Kürze",
        "change.failure.unauthenticated" => "Anmelden, um den Status zu lesen",
        "change.failure.unavailable" => {
            "Der Status der Änderungsanfrage konnte nicht gelesen werden"
        }
        "change.flag.changesRequested" => "Änderungen angefordert",
        "change.flag.conflicting" => "Konflikte",
        "change.flag.draft" => "Entwurf",
        "change.markReady" => "Bereit zum Review",
        "change.merge" => "Zusammenführen",
        "change.merge.conflicting" => "Konflikte mit {base}",
        "change.merge.mergeable" => "Keine Konflikte",
        "change.merge.unknown" => "Konflikte werden geprüft",
        "change.mergeChanged" => {
            "Neue Commits sind eingetroffen. Vor dem erneuten Öffnen des Merge-Menüs prüfen"
        }
        "change.mergeConfirm" => "Zusammenführung bestätigen",
        "change.mergeMethod.merge" => "Merge-Commit erstellen",
        "change.mergeMethod.rebase" => "Rebase und zusammenführen",
        "change.mergeMethod.squash" => "Squash und zusammenführen",
        "change.mergeNote.merge" => "Alle Commits beibehalten und einen Merge-Commit hinzufügen",
        "change.mergeNote.rebase" => "Jeden Commit auf {base} neu anwenden",
        "change.mergeNote.squash" => "Alle Commits zu einem zusammenfassen",
        "change.mergeTitle" => "{name} in {base} zusammenführen",
        "change.mergedTo" => "In {base} zusammengeführt",
        "change.number" => "#{number}",
        "change.remove" => "Aus dieser Sitzung entfernen",
        "change.review.approved" => "Genehmigt",
        "change.review.changesRequested" => "Änderungen angefordert",
        "change.review.none" => "Kein Review angefordert",
        "change.review.required" => "Review erforderlich",
        "change.row.changes" => "Änderungen",
        "change.row.checks" => "Prüfungen",
        "change.row.merge" => "Zusammenführen",
        "change.row.review" => "Review",
        "change.state.blocked" => "Aufmerksamkeit erforderlich",
        "change.state.closed" => "Geschlossen",
        "change.state.draft" => "Entwurf",
        "change.state.merged" => "Zusammengeführt",
        "change.state.open" => "Offen",
        "change.state.unknown" => "Unbekannt",
        "change.stateAria" => "Status der Änderungsanfrage: {state}",
        "change.threads" => "{count} ungelöste Diskussionen",
        "change.unserved" => {
            "Der Status von Änderungsanfragen wird für diesen Code-Host noch nicht unterstützt"
        }
        "change.view" => "Im Browser öffnen",
        "change.viewChanges" => "Änderungen anzeigen",
        "change.viewChangesAria" => {
            "Änderungen von {name} anzeigen: {added} Zeilen hinzugefügt, {deleted} Zeilen gelöscht"
        }
        "changes.local.actions" => "Aktionen für lokale Änderungen",
        "changes.local.create" => "Änderungsanfrage erstellen",
        "changes.local.prompt" => {
            "Erstelle eine Änderungsanfrage für die Änderungen dieser Sitzung"
        }
        "changes.local.summary" => "Lokale Änderungen · {count} Dateien",
        "changes.local.title" => "Lokale Änderungen",
        "changes.local.viewAria" => {
            "Lokale Änderungen · {count} Dateien, {added} Zeilen hinzugefügt, {deleted} Zeilen gelöscht"
        }
        "checkout.detached" => "Auf keinem Branch",
        "checkout.failed" => "Git-Informationen konnten nicht gelesen werden",
        "checkout.none" => "Dieses Verzeichnis ist kein Git-Repository",
        "checkout.project" => "Projektverzeichnis",
        "checkout.projectActions" => "Aktionen für das Projektverzeichnis",
        "checkout.restore" => "Wiederherstellen",
        "checkout.worktree" => "Arbeitsbaum",
        "checkout.worktreeActions" => "Aktionen für das Worktree-Verzeichnis",
        "checkout.worktreeFrom" => "Arbeitsbaum · aus {base}",
        "checks.allPassed" => "Alle {count} Prüfungen bestanden",
        "checks.group.cancelled" => "Abgebrochen",
        "checks.group.failed" => "Fehlgeschlagen",
        "checks.group.other" => "Übersprungen und andere",
        "checks.group.passed" => "Bestanden",
        "checks.group.running" => "Laufend",
        "checks.rerunFailed" => "Fehlgeschlagene erneut ausführen",
        "checks.showQuiet" => "{count} weitere anzeigen (bestanden, übersprungen)",
        "commits.all" => "Alle Commits",
        "commits.aria" => "Angezeigte Commits: {commits}",
        "commits.count" => "{count} Commits",
        "commits.failed" => "Commits konnten nicht geladen werden",
        "commits.loading" => "Commits werden geladen…",
        "commits.missing" => "Die gewählten Commits sind nicht mehr enthalten",
        "commits.notLinear" => "Diese Commits liegen nicht auf einer Verlaufslinie",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Mit gedrückter Umschalttaste aufeinanderfolgende Commits wählen",
        "commits.showAll" => "Alle Commits anzeigen",
        "commits.truncatedNewest" => "Nur die neuesten {count} Commits werden aufgeführt",
        "commits.truncatedOldest" => "Nur die ältesten {count} Commits werden aufgeführt",
        "connection.detail" => "Git- und Änderungsanfragedaten sind möglicherweise veraltet",
        "connection.title" => "Statusaktualisierungen angehalten",
        "creation.base" => "Basis",
        "creation.branch" => "Branch",
        "creation.cancel" => "Abbrechen",
        "creation.checkout" => "Dateien auschecken",
        "creation.details" => "Weitere Details",
        "creation.error" => "Grund",
        "creation.failed" => "Arbeitsbaum konnte nicht erstellt werden",
        "creation.fetch" => "{branch} abrufen",
        "creation.head" => "Aktueller HEAD",
        "creation.prepare" => "Branch erstellen",
        "creation.rename" => "Umbenennen",
        "creation.retry" => "Erneut versuchen",
        "creation.skip" => "Ohne Arbeitsbaum fortfahren",
        "creation.stopped" => "Erstellung des Arbeitsbaums angehalten",
        "creation.title" => "Arbeitsbaum wird erstellt",
        "creation.useFetched" => "Zuletzt abgerufene Version verwenden",
        "creation.waiting" => "Die Nachricht wird gesendet, sobald der Arbeitsbaum erstellt ist",
        "diff.allFiles" => "Alle {count} Dateien",
        "diff.allFilesLoading" => "Alle Dateien",
        "diff.badgeUncommitted" => "Nicht committet",
        "diff.base.aria" => "Basis-Branch: {base}",
        "diff.base.automatic" => "Standard",
        "diff.base.empty" => "Keine passenden Branches",
        "diff.base.loading" => "Branches werden gelesen…",
        "diff.base.local" => "Lokale Branches",
        "diff.base.note" => {
            "Vergleich mit der Merge-Basis von HEAD und dem gewählten Branch, einschließlich nicht committeter Änderungen"
        }
        "diff.base.remote" => "Remote-Branches",
        "diff.base.search" => "Branches suchen",
        "diff.base.uncommitted" => "Einschließlich nicht committeter Änderungen",
        "diff.base.worktree" => "Start des Arbeitsbaums",
        "diff.baseMissing" => {
            "Der Basis-Branch {base} wurde nicht gefunden; er wurde möglicherweise gelöscht"
        }
        "diff.baseUnrelated" => "{base} hat keinen gemeinsamen Verlauf mit HEAD",
        "diff.binary" => "Binärdatei; Änderungen können nicht angezeigt werden",
        "diff.binaryLabel" => "Binär",
        "diff.collapseAll" => "Alle Dateien einklappen",
        "diff.copyPath" => "Pfad kopieren",
        "diff.deletedFile" => "Gelöscht",
        "diff.empty" => "Keine Änderungen",
        "diff.error" => "Änderungen konnten nicht gelesen werden",
        "diff.expandAll" => "Alle Dateien aufklappen",
        "diff.expandDown" => "{count} Zeilen nach unten einblenden",
        "diff.expandUp" => "{count} Zeilen nach oben einblenden",
        "diff.fileTooLarge" => "Diese Datei ist zu groß zum Anzeigen",
        "diff.fileTree" => "Dateibaum",
        "diff.filterConfigFailed" => {
            "Die Git-Filtereinstellungen konnten nicht vollständig gelesen werden. Es wurde kein Vergleich ausgeführt. Prüfe die Git-Einstellungen und das Ausgabelimit und versuche es erneut."
        }
        "diff.filterFiles" => "Dateien filtern…",
        "diff.hideFileTree" => "Dateibaum ausblenden",
        "diff.largeCollapsed" => "Große Datei: {count} geänderte Zeilen eingeklappt",
        "diff.loading" => "Änderungen werden gelesen…",
        "diff.moreActions" => "Weitere Aktionen für {name}",
        "diff.moreOptions" => "Weitere Ansichtsoptionen",
        "diff.moveFileTreeRight" => "Dateibaum nach rechts verschieben",
        "diff.newFile" => "Neue Datei",
        "diff.noForkPoint" => {
            "Kein Verzweigungspunkt für diesen Branch gefunden; einen Basis-Branch oder einen anderen Bereich wählen"
        }
        "diff.noMatchingFiles" => "Keine passenden Dateien",
        "diff.nowrap" => "Lange Zeilen nicht umbrechen",
        "diff.omitted" => "{count} weitere nicht verfolgte Dateien werden nicht angezeigt",
        "diff.openFileInBrowser" => "Datei im Browser ansehen",
        "diff.openFileInSidebar" => "Die gesamte Datei in der Seitenleiste öffnen",
        "diff.refresh" => "Änderungen aktualisieren",
        "diff.renamed" => "Umbenannt von {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Dateibaum skalieren",
        "diff.scope.branch" => "Branch",
        "diff.scope.staged" => "Vorgemerkt",
        "diff.scope.uncommitted" => "Nicht committet",
        "diff.scope.unstaged" => "Nicht vorgemerkt",
        "diff.scopeNote.staged" => "Vergleich des Index mit HEAD",
        "diff.scopeNote.uncommitted" => {
            "Vergleich mit HEAD, einschließlich nicht verfolgter Dateien"
        }
        "diff.scopeNote.unstaged" => {
            "Vergleich mit dem Index, einschließlich nicht verfolgter Dateien"
        }
        "diff.showFileTreeLeft" => "Dateibaum links anzeigen",
        "diff.split" => "Nebeneinander anzeigen",
        "diff.splitAria" => "Nebeneinander",
        "diff.stale" => {
            "Der lokale Branch hat {count} nicht gepushte Commits; angezeigt werden die Änderungen der Änderungsanfrage"
        }
        "diff.tab" => "Änderungen",
        "diff.tabNumbered" => "Änderungen in #{number}",
        "diff.tooLarge" => "Diese Änderungen sind zu groß, um sie hier anzuzeigen",
        "diff.unchanged" => "{count} unveränderte Zeilen",
        "diff.unchangedRest" => "Übrige unveränderte Zeilen",
        "diff.unified" => "In einer Spalte anzeigen",
        "diff.useAutomaticBase" => "Standard-Basis-Branch verwenden",
        "diff.viewInBrowser" => "Im Browser ansehen",
        "diff.wrap" => "Lange Zeilen umbrechen",
        "diff.wrapAria" => "Zeilen umbrechen",
        "duration.hours" => "{hours} Std. {minutes} Min.",
        "duration.minutes" => "{minutes} Min. {seconds} Sek.",
        "duration.seconds" => "{seconds} Sek.",
        "filterLens.aria" => "Filterlinse",
        "filterLens.chosenAria" => "Filterlinse: {lens}",
        "filterLens.clear" => "Linse entfernen",
        "filterLens.failed" => "Die Linse „{lens}“ wurde nicht fertig: {message}",
        "filterLens.folded" => "{count} Änderungen ohne Bezug zu „{lens}“ eingeklappt",
        "filterLens.heading" => "Filterlinsen",
        "filterLens.interrupted" => "Die Linse „{lens}“ wurde vor dem Ende unterbrochen",
        "filterLens.label" => "Linse",
        "filterLens.none" => "Keine Linse",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "Die Linse „{lens}“ wurde entfernt",
        "filterLens.stale" => {
            "Die Änderungen wurden neu gelesen; aktualisieren, um nach „{lens}“ zu filtern"
        }
        "filterLens.unfold" => "Anzeigen",
        "fold.less" => "Weniger anzeigen",
        "fold.more" => "{count} weitere anzeigen",
        "fold.name" => "{label} (Änderungsanfragen)",
        "header.attention" => "Änderungsanfragen dieser Sitzung erfordern Aufmerksamkeit",
        "issues.aria" => "Issue {label} öffnen: {title}",
        "issues.label" => "Verknüpfte Issues",
        "issues.more" => " und weitere",
        "issues.separator" => ", ",
        "lens.all" => "Alle",
        "lens.aria" => "Prüfebene",
        "lens.empty" => "Keine Dateien anzuzeigen",
        "lens.implementation" => "Implementierung",
        "lens.interface" => "Schnittstelle",
        "lens.menuAria" => "Prüfebene: {lens}",
        "lens.test" => "Tests",
        "lens.testHidden" => "Testdateien sind ausgeblendet",
        "list.more" => "{count} weitere Änderungsanfragen",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "Im eigenen Arbeitsbaum",
        "missing.kept" => {
            "Der Arbeitsbaum von Branch {branch} kann am ursprünglichen Ort wiederhergestellt werden. Nicht committete Änderungen vor dem Entfernen können nicht wiederhergestellt werden"
        }
        "missing.leave" => "Im Projekt fortfahren",
        "missing.recreated" => {
            "Branch {branch} wurde ebenfalls entfernt. Er wird vom ursprünglichen Commit des Arbeitsbaums neu erstellt, ohne spätere Commits oder nicht committete Änderungen"
        }
        "missing.restore" => "Arbeitsbaum wiederherstellen",
        "missing.title" => "Arbeitsbaum nicht verfügbar",
        "missing.unknown" => {
            "Die Wiederherstellung ist unvollständig und Branch {branch} kann nicht geprüft werden. Den Fehler beheben und erneut versuchen oder im Projekt fortfahren"
        }
        "missing.waiting" => {
            "Die Nachricht wird gesendet, nachdem der Arbeitsbaum wiederhergestellt wurde oder Sie im Projekt fortfahren"
        }
        "nameDialog.auto" => "Generierten Namen verwenden",
        "nameDialog.cancel" => "Abbrechen",
        "nameDialog.close" => "Schließen",
        "nameDialog.confirm" => "Speichern",
        "nameDialog.field" => "Branch-Name",
        "nameDialog.hint" => {
            "Die erste Nachricht erstellt diesen Branch aus {branch}; das Arbeitsbaumverzeichnis erhält denselben Namen"
        }
        "nameDialog.hintHead" => {
            "Die erste Nachricht erstellt diesen Branch aus dem aktuellen HEAD; das Arbeitsbaumverzeichnis erhält denselben Namen"
        }
        "nameDialog.prefixOnly" => "Namen nach dem Präfix eingeben",
        "nameDialog.retry" => "Erneut versuchen",
        "nameDialog.retryTitle" => "Branch umbenennen",
        "nameDialog.title" => "Neuen Branch benennen",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Grund anzeigen",
        "restoration.prepare" => "Arbeitsbaum vorbereiten",
        "restoration.title" => "Arbeitsbaum wird wiederhergestellt",
        "retry" => "Erneut versuchen",
        "review.addComment" => "Kommentar hinzufügen",
        "review.addToInput" => "Zum Eingabefeld hinzufügen",
        "review.approve" => "Genehmigen",
        "review.browserDraft" => "Browser-Entwurf",
        "review.browserDrafts" => {
            "{count} Kommentarentwürfe sind nur in diesem Browser gespeichert, nicht in deiner ausstehenden {forge}-Review. Füge sie zuerst zur Review hinzu oder lösche sie."
        }
        "review.cancel" => "Abbrechen",
        "review.close" => "Schließen",
        "review.comment" => "Kommentar schreiben…",
        "review.commentOnly" => "Kommentieren",
        "review.confirmRetry" => "Geprüft; erneutes Senden erlauben",
        "review.decisionsLimited" => {
            "{forge} erlaubt bei diesem {noun} nur Kommentare, keine Genehmigung und keine Änderungsanforderung."
        }
        "review.discard" => "Review verwerfen",
        "review.discardConfirm" => {
            "Deine ausstehende Review und ihre {count} Kommentare verwerfen? Das lässt sich nicht rückgängig machen."
        }
        "review.discarded" => "Review verworfen",
        "review.discarding" => "Wird verworfen…",
        "review.done" => "Fertig",
        "review.drafts" => "Ausstehende Kommentare ({count})",
        "review.edit" => "Bearbeiten",
        "review.failed" => "Übermittlung fehlgeschlagen: {message}",
        "review.hostActions" => "{forge}-Kommentaroptionen",
        "review.inputFailed" => {
            "Die Referenz kann noch nicht eingefügt werden. Versuche es später erneut."
        }
        "review.loadFailed" => "Entwürfe konnten nicht gelesen werden. Prüfe den Browserspeicher.",
        "review.outdated" => "Code aktualisiert",
        "review.pending" => "Ausstehend",
        "review.publish" => "Einzelnen Kommentar veröffentlichen",
        "review.published" => "Auf {forge} veröffentlicht",
        "review.publishing" => "Wird veröffentlicht…",
        "review.queue" => "Zur Review hinzufügen",
        "review.quoted" => "Zum Eingabefeld hinzugefügt",
        "review.range" => "{range} kommentieren",
        "review.recheck" => "Auf {forge} ansehen",
        "review.recordActions" => "Aktionen für den Kommentar zu {range}",
        "review.recordRemoved" => "Entfernt",
        "review.remove" => "Löschen",
        "review.removeRecord" => "Entfernen",
        "review.requestChanges" => "Änderungen anfordern",
        "review.saveFailed" => {
            "Der Entwurf konnte nicht gespeichert werden. Prüfe den Browserspeicher."
        }
        "review.selectLine" => "Zeile {line} auswählen",
        "review.stale" => {
            "Der {noun} enthält neue Commits. Aktualisiere die Ansicht und wähle die Zeilen erneut aus."
        }
        "review.startReview" => "Review starten",
        "review.submit" => "Review absenden",
        "review.submitted" => "Review abgesendet",
        "review.submitting" => "Wird gesendet…",
        "review.summary" => "Zusammenfassung der Review…",
        "review.summaryRequired" => {
            "Gib eine Zusammenfassung des Reviews ein, um Änderungen anzufordern."
        }
        "review.unknown" => {
            "Das Ergebnis der Übermittlung ist unbekannt. Prüfe {forge} vor einer erneuten Veröffentlichung."
        }
        "review.unsupported" => "Dieser Dienst unterstützt keine Review-Übermittlung.",
        "reviewPage.addToChat" => "Zum Chat hinzufügen",
        "reviewPage.addToChatFailed" => "Konnte nicht zum Chat hinzugefügt werden",
        "reviewPage.addedToChat" => "Zum Chat hinzugefügt",
        "reviewPage.back" => "Zurück zur Liste",
        "reviewPage.chat.headline" => "{name} reviewen",
        "reviewPage.chat.mismatch" => {
            "Der Arbeitsbereich ist kein Checkout von {repository}, daher kann der Agent den Code dieser Änderungsanfrage nicht lesen."
        }
        "reviewPage.chat.new" => "Neue Unterhaltung",
        "reviewPage.chat.openMain" => "In der Hauptansicht öffnen",
        "reviewPage.chat.prompt.checks" => "Fehlgeschlagene Prüfungen erklären",
        "reviewPage.chat.prompt.review" => "Diese Änderungsanfrage reviewen",
        "reviewPage.chat.prompt.test" => "Auschecken und zugehörige Tests ausführen",
        "reviewPage.chat.reference" => "Änderungsanfrage {name}: {title}\\n{url}",
        "reviewPage.chat.stageFailed" => {
            "Die Änderungsanfrage konnte nicht mit der Unterhaltung verknüpft werden"
        }
        "reviewPage.chat.unavailable" => "Unterhaltung nicht verfügbar",
        "reviewPage.chat.workspaceFailed" => {
            "Dieser Arbeitsbereich konnte nicht geöffnet werden: {message}"
        }
        "reviewPage.chatQuotes" => "{count} Zitate zum Senden",
        "reviewPage.copyTitle" => "Titel kopieren",
        "reviewPage.countAria" => "{count} Änderungsanfragen warten auf Ihr Review",
        "reviewPage.created" => "Erstellt {time}",
        "reviewPage.description" => "Beschreibung",
        "reviewPage.descriptionEmpty" => "Keine Beschreibung",
        "reviewPage.descriptionFailed" => "Beschreibung konnte nicht gelesen werden: {message}",
        "reviewPage.empty.search" => "Keine passenden Änderungsanfragen",
        "reviewPage.empty.section" => "Keine Änderungsanfragen",
        "reviewPage.filter" => "Filtern",
        "reviewPage.filter.allRepositories" => "Alle Repositorys",
        "reviewPage.filter.back" => "Zurück",
        "reviewPage.filter.compact" => "Kompakt",
        "reviewPage.filter.detailed" => "Ausführlich",
        "reviewPage.filter.directOnly" => "Nur direkt an mich gerichtete Anfragen",
        "reviewPage.filter.repository" => "Repository",
        "reviewPage.filter.requests" => "Review-Anfragen",
        "reviewPage.filter.teamRequests" => "Team-Anfragen einbeziehen",
        "reviewPage.filter.view" => "Ansicht",
        "reviewPage.hideList" => "Liste ausblenden",
        "reviewPage.hint.approved" => "Genehmigt",
        "reviewPage.hint.approvedByYou" => "Von Ihnen genehmigt",
        "reviewPage.hint.changesRequested" => "Änderungen angefordert",
        "reviewPage.hint.rerequested" => "Sie haben Änderungen angefordert · Erneut angefragt",
        "reviewPage.hint.team" => "Team {team}",
        "reviewPage.issuesMore" => "und {count} weitere",
        "reviewPage.issuesMoreTruncated" => "und {count}+ weitere",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "Alle Labels: {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "Liste von {host} konnte nicht gelesen werden: {message}",
        "reviewPage.loadFailed" => "Änderungsanfrage konnte nicht gelesen werden",
        "reviewPage.loading" => "Listen werden gelesen",
        "reviewPage.markdown.code" => "Code",
        "reviewPage.markdown.copied" => "Kopiert",
        "reviewPage.markdown.copy" => "Kopieren",
        "reviewPage.markdown.footnotes" => "Fußnoten",
        "reviewPage.markdown.unwrap" => "Zeilen nicht umbrechen",
        "reviewPage.markdown.wrap" => "Zeilen umbrechen",
        "reviewPage.more" => "Weitere Aktionen",
        "reviewPage.noHosts" => "Kein Code-Host listet Änderungsanfragen",
        "reviewPage.noHostsHint" => {
            "Aktivieren Sie die GitHub-Komponente, um Änderungsanfragen aufzulisten, die Ihr Review anfragen, die Sie erstellt haben und an denen Sie beteiligt sind."
        }
        "reviewPage.notFound" => {
            "Die Änderungsanfrage existiert nicht oder Sie haben keinen Zugriff"
        }
        "reviewPage.openUrl" => "{url} öffnen",
        "reviewPage.panel" => "Code-Review",
        "reviewPage.quoteToChat" => "Im Chat zitieren",
        "reviewPage.refresh" => "Status aktualisieren",
        "reviewPage.requestReview" => "Review anfordern",
        "reviewPage.search" => "Suchen oder Link einer Änderungsanfrage einfügen",
        "reviewPage.section.authored" => "Von mir erstellt",
        "reviewPage.section.involved" => "Mit mir verbunden",
        "reviewPage.section.reviewRequested" => "Review angefragt",
        "reviewPage.select" => "Änderungsanfrage auswählen",
        "reviewPage.selectHint" => {
            "Wählen Sie eine aus der Liste oder fügen Sie einen Link in die Suche ein."
        }
        "reviewPage.showAll" => "Alle {count} anzeigen",
        "reviewPage.showList" => "Liste einblenden",
        "reviewPage.signIn" => {
            "Melden Sie sich bei {host} an, um Ihre Änderungsanfragen aufzulisten"
        }
        "reviewPage.status" => "Status",
        "reviewPage.streamFailed" => "Die Verbindung der Liste wurde beendet",
        "reviewPage.tab.changes" => "Änderungen",
        "reviewPage.tab.chat" => "Chat",
        "reviewPage.tab.summary" => "Übersicht",
        "reviewPage.tabs" => "Details der Änderungsanfrage",
        "reviewPage.title" => "Code-Review",
        "reviewPage.truncated" => "{count} weitere nicht aufgeführt",
        "reviewPage.unrecognized" => "DSH erkennt den Host dieses Links nicht",
        "reviewPage.unrecognizedHint" => {
            "Hier öffnen sich nur Hosts, die eine aktivierte Code-Host-Komponente bedient."
        }
        "reviewPage.updated" => "Aktualisiert {time}",
        "reviewers.approved" => "Genehmigt",
        "reviewers.bot" => "Bot",
        "reviewers.changesRequested" => "Änderungen angefordert",
        "reviewers.codeOwner" => "Code-Owner",
        "reviewers.commented" => "Kommentiert",
        "reviewers.dismissed" => "Verworfen",
        "reviewers.empty" => "Keine passenden Personen",
        "reviewers.loadFailed" => "Personen konnten nicht aufgelistet werden",
        "reviewers.loading" => "Personen werden geladen",
        "reviewers.none" => "Noch keine Reviewer",
        "reviewers.older" => "Vor dem neuesten Commit",
        "reviewers.pending" => "Ausstehend",
        "reviewers.requestMore" => "Review bei jemand anderem anfordern…",
        "reviewers.rerequestAria" => "Review von {login} erneut anfordern",
        "reviewers.search" => "Personen suchen",
        "reviewers.suggested" => "Vorgeschlagen",
        "reviewers.team" => "Team",
        "reviewers.truncated" => {
            "Nicht alle Reviewer sind aufgeführt; die Anfrage im Browser zeigt alle"
        }
        "settings.readOnly" => "Diese Bereitstellung speichert Einstellungen schreibgeschützt.",
        "settings.retainOnArchive.description" => {
            "Eingeschaltet behält das Archivieren einer Sitzung den von ihr erstellten Arbeitsbaum; ausgeschaltet wird ein sauberer, nicht referenzierter Arbeitsbaum entfernt, während Branch und Commits erhalten bleiben."
        }
        "settings.retainOnArchive.title" => "Arbeitsbäume beim Archivieren behalten",
        "settings.save" => "Speichern",
        "settings.saveFailed" => {
            "Die Bereitstellung hat diese Werte nicht übernommen; sie wurden zur Korrektur belassen."
        }
        "settings.saving" => "Wird gespeichert…",
        "settings.unavailable" => "Die Arbeitsbaum-Einstellungen sind nicht verfügbar.",
        "signin.copy" => "Anmeldebefehl kopieren",
        "signin.copyShort" => "Kopieren",
        "signin.title" => "Bei {host} anmelden",
        "signin.unavailable" => "Änderungsanfragen auf {host} können nicht gelesen werden",
        "stream.failed" => "Das Panel für Änderungsanfragen konnte nicht geladen werden",
        "tab.title" => "Änderungsanfragen",
        "tests.hide" => "Testdateien ausblenden",
        "tests.hideHint" => {
            "Blendet Tests, Snapshots, Sprachdateien, Lockfiles und generierte Dateien aus"
        }
        "thread.author" => "Autor",
        "thread.back" => "Zurück zu den Änderungen",
        "thread.bot" => "Bot",
        "thread.close" => "Threadliste schließen",
        "thread.codeBlock" => "Codeblock",
        "thread.collapse" => "Zuklappen",
        "thread.commentActions" => "Aktionen für den Kommentar von {author}",
        "thread.copied" => "Kopiert",
        "thread.copy" => "Kopieren",
        "thread.deleteConfirm" => "Diesen Kommentar löschen?",
        "thread.deleteLast" => {
            "Diesen Kommentar löschen? Er ist der einzige im Thread, daher wird auch der Thread gelöscht."
        }
        "thread.deletedAuthor" => "Gelöschtes Konto",
        "thread.deleting" => "Wird gelöscht…",
        "thread.editAria" => "Kommentar bearbeiten",
        "thread.elsewhereTag" => "Nicht in den gewählten Commits",
        "thread.empty" => "Noch keine Review-Threads",
        "thread.expand" => "Aufklappen",
        "thread.fileLevel" => "Thread zur Datei",
        "thread.filter.all" => "Alle",
        "thread.filter.resolved" => "Gelöst",
        "thread.filter.unresolved" => "Ungelöst",
        "thread.filterAria" => "Threads filtern",
        "thread.footnotes" => "Fußnoten",
        "thread.hideOriginal" => "Datei in diesem Commit ausblenden",
        "thread.inputFailed" => {
            "Das Eingabefeld konnte diesen Thread nicht aufnehmen; später erneut versuchen"
        }
        "thread.list" => "Threads",
        "thread.listAria" => "Review-Threads, insgesamt {count}",
        "thread.loadFailed" => "{forge}-Threads konnten nicht gelesen werden: {message}",
        "thread.next" => "Zum nächsten ungelösten Thread springen",
        "thread.none" => "Keine Threads entsprechen diesem Filter",
        "thread.onCommit" => "auf {commit}",
        "thread.openAll" => "Auf {forge} ansehen",
        "thread.openOnHost" => "Auf {forge} ansehen",
        "thread.originalFailed" => {
            "Die Datei in diesem Commit konnte nicht gelesen werden: {message}"
        }
        "thread.originalLoading" => "Datei in diesem Commit wird gelesen…",
        "thread.originally" => "Ursprünglich {range}",
        "thread.outdatedSection" => {
            "{count} veraltete Threads: Spätere Commits haben ihren Code geändert"
        }
        "thread.outdatedTag" => "Veraltet",
        "thread.replies" => "{count} Antworten",
        "thread.reply" => "Antworten",
        "thread.replyActions" => "Antwortoptionen",
        "thread.replyPlaceholder" => "Antworten…",
        "thread.resolve" => "Thread lösen",
        "thread.resolvedRow" => "Gelöster Thread · {author}",
        "thread.save" => "Speichern",
        "thread.saving" => "Wird gespeichert…",
        "thread.treeCount" => "{count} ungelöste Threads",
        "thread.truncated" => "Zu viele Threads; die ersten {count} werden angezeigt",
        "thread.unresolve" => "Lösung aufheben",
        "thread.unresolvedAria" => "{name} hat {count} ungelöste Threads; zum nächsten springen",
        "thread.unresolvedCount" => "{count} ungelöst",
        "thread.unwrap" => "Zeilen nicht umbrechen",
        "thread.viewOriginal" => "Datei in diesem Commit ansehen",
        "thread.wrap" => "Zeilen umbrechen",
        "thread.writeFailed" => "{forge} hat die Änderung nicht übernommen: {message}",
        "thread.writeStale" => {
            "Der {noun} enthält neue Commits. Die Threads werden am neuen Head neu gelesen; prüfe sie und versuche es erneut."
        }
        "thread.writeUnknown" => {
            "Es ließ sich nicht bestätigen, ob {forge} die Änderung übernommen hat. Die Threads werden neu gelesen; prüfe sie vor einem erneuten Versuch."
        }
        "thread.writeUnsupported" => "Dieser Dienst unterstützt hier keine Änderungen an Threads.",
        "time.days" => "vor {n} Tagen",
        "time.finished" => "{state} · {time}",
        "time.hours" => "vor {n} Std.",
        "time.minutes" => "vor {n} Min.",
        "time.months" => "vor {n} Monaten",
        "time.now" => "gerade eben",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}min",
        "time.short.months" => "{n}mo",
        "time.short.now" => "jetzt",
        "time.short.years" => "{n}y",
        "time.years" => "vor {n} Jahren",
        "toast.actionUnknown" => {
            "Ob die Aktion für {name} wirksam wurde, ließ sich nicht bestätigen. Vor einem neuen Versuch im Browser prüfen."
        }
        "toast.archiveCleanupFailed" => {
            "Archiviert; der Arbeitsbaum konnte nicht entfernt werden. Der Branch bleibt erhalten. Prüfe den Arbeitsbaum."
        }
        "toast.archiveCleanupScheduled" => "Archiviert; der Arbeitsbaum wird entfernt",
        "toast.branchUpdateFailed" => "Der Branch konnte nicht aktualisiert werden: {message}",
        "toast.branchUpdateStale" => "{name} hat neue Commits. Bitte vor dem Aktualisieren prüfen.",
        "toast.branchUpdated" => "Aktualisierung des Branches von {name} gestartet",
        "toast.branchesFailed" => "Branches konnten nicht gelesen werden",
        "toast.copied" => "Link kopiert",
        "toast.copyFailed" => "Das Kopieren ist fehlgeschlagen",
        "toast.expandFailed" => "Unveränderte Zeilen konnten nicht angezeigt werden: {message}",
        "toast.expandStale" => {
            "Die Datei wurde nach dem Lesen der Änderungen verändert; vor dem Aufklappen aktualisieren"
        }
        "toast.leaveFailed" => "Wechsel zum Projektverzeichnis fehlgeschlagen; erneut versuchen",
        "toast.markReadyFailed" => "Konnte nicht als bereit markiert werden: {message}",
        "toast.markedReady" => "{name} ist zum Review bereit",
        "toast.mergeFailed" => "Zusammenführung fehlgeschlagen: {message}",
        "toast.mergeStale" => "{name} enthält neue Commits; vor dem Zusammenführen prüfen",
        "toast.merged" => "{name} wurde zusammengeführt",
        "toast.pathCopied" => "Pfad kopiert",
        "toast.promptFailed" => "Nachricht konnte nicht gesendet werden",
        "toast.prompted" => "Gesendet: {text}",
        "toast.refreshFailed" => "Aktualisierung fehlgeschlagen",
        "toast.removeFailed" => "Entfernen fehlgeschlagen",
        "toast.removed" => "{name} wurde aus dieser Sitzung entfernt",
        "toast.rerunFailed" => "Die Prüfungen konnten nicht erneut ausgeführt werden: {message}",
        "toast.rerunRequested" => "Erneute Ausführung der Prüfungen von {name} angefordert",
        "toast.rerunStale" => {
            "{name} hat neue Commits. Prüfungen des neuen Commits ansehen, bevor sie erneut ausgeführt werden."
        }
        "toast.restoreFailed" => "Arbeitsbaum konnte nicht wiederhergestellt werden: {message}",
        "toast.restored" => "Arbeitsbaum wiederhergestellt",
        "toast.reviewRequestFailed" => "Das Review konnte nicht angefordert werden: {message}",
        "toast.reviewRequested" => "Review von {name} bei {login} angefordert",
        "toast.undo" => "Rückgängig machen",
        "toast.undoFailed" => "Rückgängig machen fehlgeschlagen",
        "toast.worktreeFailed" => "Die Arbeitsbaum-Option konnte nicht geändert werden",
        "toast.worktreeStarted" => {
            "Diese Sitzung wurde bereits gestartet und kann nicht mehr zu einem Arbeitsbaum wechseln"
        }
        "viewed.aria" => "{name} als angesehen markieren",
        "viewed.changed" => "Seit dem Ansehen geändert",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Alle Dateien darin sind angesehen",
        "viewed.hint" => "V schaltet die aktuelle Datei um",
        "viewed.hintHost" => "Auf {forge} gespeichert · V schaltet die aktuelle Datei um",
        "viewed.label" => "Angesehen",
        "viewed.progress" => "{viewed} / {total} angesehen",
        "viewed.progressAria" => "Angesehene Dateien",
        "viewed.readFailed" => {
            "Der Ansichtsstatus konnte nicht von {forge} gelesen werden, daher lassen sich keine Dateien markieren: {message}"
        }
        "viewed.saveFailed" => "Der Ansichtsstatus konnte nicht gespeichert werden",
        "viewed.saving" => "Wird auf {forge} gespeichert…",
        "viewed.syncFailed" => {
            "Die Ansichtsmarkierung konnte nicht auf {forge} gespeichert werden: {message}"
        }
        "viewed.syncStale" => {
            "Der {noun} hat neue Commits, daher wurde die Ansichtsmarkierung nicht gespeichert. Aktualisieren und die Datei erneut markieren."
        }
        "viewed.syncUnknown" => {
            "Es ließ sich nicht bestätigen, dass die Ansichtsmarkierung gespeichert wurde: {message}. Zum Prüfen des tatsächlichen Stands aktualisieren."
        }
        "viewed.unavailable" => "Der Ansichtsstatus konnte nicht von {forge} gelesen werden",
        "worktree.base" => "Aus {branch}",
        "worktree.baseHead" => "Aus dem aktuellen HEAD",
        "worktree.blocked.outside-writable-root" => {
            "Die Git-Daten liegen außerhalb der beschreibbaren Verzeichnisse, etwa wenn der Arbeitsbereich selbst ein Arbeitsbaum ist; Arbeitsbäume werden hier noch nicht unterstützt"
        }
        "worktree.blocked.read-only" => {
            "Eine schreibgeschützte Sitzung kann keinen Arbeitsbaum verwenden"
        }
        "worktree.currentBranch" => "Aktuell",
        "worktree.currentBranchTip" => "Aktueller Branch: {branch}",
        "worktree.detachedTip" => "Auf keinem Branch · {commit}",
        "worktree.hint" => {
            "Diese Sitzung in einem eigenen Arbeitsbaum ausführen: Beim Senden wird aus dem gewählten Branch ein neuer erstellt; Änderungen und Commits lassen das Projektverzeichnis unverändert"
        }
        "worktree.label" => "Neuer Arbeitsbaum",
        "worktree.name.add" => "Neuen Branch benennen…",
        "worktree.name.auto" => "Generiert",
        "worktree.name.label" => "Name des neuen Branches",
        "worktree.namedTip" => "Neuer Branch {name} aus {branch}",
        "worktree.namedTipHead" => "Neuer Branch {name} aus dem aktuellen HEAD",
        "worktree.pinned" => "Aktueller Branch und Standard-Branches der Remotes",
        "worktree.remoteDefault" => "Remote-Standard",
        "worktree.remoteGroup" => "Remote · {remote}",
        _ => return None,
    })
}

fn ru(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "Ещё заметок в этом файле не показано: {count}",
        "annotation.outdated" => "Заметки к более раннему изменению · {count}",
        "branch.behind" => "Отстаёт от {base}",
        "branch.changed" => "Появились новые коммиты. Проверьте их и откройте меню снова.",
        "branch.confirm" => "Подтвердить обновление",
        "branch.linked" => "Рабочее дерево: {path}",
        "branch.method.merge" => "Обновить коммитом слияния",
        "branch.method.rebase" => "Обновить через rebase",
        "branch.missing" => "Рабочее дерево недоступно: {path}",
        "branch.note.merge" => "Добавляет в ветку коммит слияния",
        "branch.note.rebase" => "Переносит коммиты ветки на {base}, переписывая их",
        "branch.project" => "Каталог проекта: {path}",
        "branch.update" => "Обновить ветку",
        "branch.updateTitle" => "Обновить {head} новыми коммитами из {base}",
        "branch.worktree" => "Рабочее дерево (на основе {base}): {path}",
        "branchName.at" => "Ветка не может называться «@»",
        "branchName.at-brace" => "Имя ветки не может содержать «@{»",
        "branchName.character" => "Имя ветки не может содержать ~ ^ : ? * [ и \\",
        "branchName.dot-segment" => "Ни одна часть между косыми чертами не может начинаться с «.»",
        "branchName.double-dot" => "Имя ветки не может содержать «..»",
        "branchName.double-slash" => "Имя ветки не может содержать «//»",
        "branchName.empty" => "Введите имя ветки",
        "branchName.exists" => "Ветка {name} уже существует",
        "branchName.invalid" => "Git не принимает это имя ветки",
        "branchName.leading-dash" => "Имя ветки не может начинаться с «-»",
        "branchName.leading-slash" => "Имя ветки не может начинаться с «/»",
        "branchName.lock-segment" => {
            "Ни одна часть между косыми чертами не может заканчиваться на «.lock»"
        }
        "branchName.space" => "Имя ветки не может содержать пробелы",
        "branchName.trailing-dot" => "Имя ветки не может заканчиваться на «.»",
        "branchName.trailing-slash" => "Имя ветки не может заканчиваться на «/»",
        "change.actions" => "Действия для {name}",
        "change.check.queued" => "В очереди",
        "change.check.running" => "Выполняется",
        "change.checks.cancelled" => "Отменено: {count}",
        "change.checks.failed" => "Не пройдено: {count}",
        "change.checks.loadFailed" => "Не удалось загрузить остальные проверки: {message}",
        "change.checks.loading" => "Загрузка остальных проверок",
        "change.checks.other" => "Других: {count}",
        "change.checks.passed" => "Пройдено: {count}",
        "change.checks.retry" => "Повторить загрузку проверок",
        "change.checks.running" => "Выполняется: {count}",
        "change.checks.truncated" => "Загружено проверок: {count}; доступны другие",
        "change.ci.cancelled" => "Проверок отменено: {count}",
        "change.ci.failed" => "Не пройдено проверок: {count}",
        "change.ci.failedUnlisted" => "Проверки не пройдены",
        "change.ci.none" => "Нет проверок",
        "change.ci.passed" => "Проверки пройдены",
        "change.ci.running" => "Проверки выполняются",
        "change.collapse" => "Свернуть {name}",
        "change.copy" => "Копировать ссылку на запрос",
        "change.expand" => "Развернуть {name}",
        "change.failure.notFound" => "Запрос не существует или недоступен",
        "change.failure.rateLimited" => {
            "Хостинг кода ограничивает запросы; скоро будет повторная попытка"
        }
        "change.failure.unauthenticated" => "Войдите, чтобы увидеть состояние",
        "change.failure.unavailable" => "Не удалось прочитать состояние запроса",
        "change.flag.changesRequested" => "Запрошены изменения",
        "change.flag.conflicting" => "Конфликты",
        "change.flag.draft" => "Черновик",
        "change.markReady" => "Готов к ревью",
        "change.merge" => "Объединить",
        "change.merge.conflicting" => "Конфликты с {base}",
        "change.merge.mergeable" => "Нет конфликтов",
        "change.merge.unknown" => "Проверка конфликтов",
        "change.mergeChanged" => {
            "Появились новые коммиты. Проверьте их перед повторным открытием меню слияния"
        }
        "change.mergeConfirm" => "Подтвердить слияние",
        "change.mergeMethod.merge" => "Создать коммит слияния",
        "change.mergeMethod.rebase" => "Перебазировать и объединить",
        "change.mergeMethod.squash" => "Объединить со сжатием",
        "change.mergeNote.merge" => "Сохранить все коммиты и добавить коммит слияния",
        "change.mergeNote.rebase" => "Перенести каждый коммит на {base}",
        "change.mergeNote.squash" => "Объединить все коммиты в один",
        "change.mergeTitle" => "Объединить {name} с {base}",
        "change.mergedTo" => "Объединён с {base}",
        "change.number" => "#{number}",
        "change.remove" => "Удалить из этого сеанса",
        "change.review.approved" => "Одобрен",
        "change.review.changesRequested" => "Запрошены изменения",
        "change.review.none" => "Ревью не запрошено",
        "change.review.required" => "Требуется ревью",
        "change.row.changes" => "Изменения",
        "change.row.checks" => "Проверки",
        "change.row.merge" => "Объединить",
        "change.row.review" => "Ревью",
        "change.state.blocked" => "Требует внимания",
        "change.state.closed" => "Закрыт",
        "change.state.draft" => "Черновик",
        "change.state.merged" => "Объединён",
        "change.state.open" => "Открыт",
        "change.state.unknown" => "Неизвестен",
        "change.stateAria" => "Состояние запроса: {state}",
        "change.threads" => "Нерешённых обсуждений: {count}",
        "change.unserved" => "Состояние запросов этого хостинга кода пока не поддерживается",
        "change.view" => "Открыть в браузере",
        "change.viewChanges" => "Показать изменения",
        "change.viewChangesAria" => {
            "Просмотреть изменения {name}: добавлено строк — {added}, удалено — {deleted}"
        }
        "changes.local.actions" => "Действия с локальными изменениями",
        "changes.local.create" => "Создать запрос на изменение",
        "changes.local.prompt" => "Создай запрос на изменение для изменений этого сеанса",
        "changes.local.summary" => "Локальные изменения · файлов: {count}",
        "changes.local.title" => "Локальные изменения",
        "changes.local.viewAria" => {
            "Локальные изменения · файлов: {count}, добавлено строк — {added}, удалено — {deleted}"
        }
        "checkout.detached" => "Вне ветки",
        "checkout.failed" => "Не удалось прочитать сведения Git",
        "checkout.none" => "Этот каталог не является репозиторием Git",
        "checkout.project" => "Каталог проекта",
        "checkout.projectActions" => "Действия с каталогом проекта",
        "checkout.restore" => "Восстановить",
        "checkout.worktree" => "Рабочее дерево",
        "checkout.worktreeActions" => "Действия с каталогом рабочего дерева",
        "checkout.worktreeFrom" => "Рабочее дерево · на основе {base}",
        "checks.allPassed" => "Все проверки пройдены: {count}",
        "checks.group.cancelled" => "Отменены",
        "checks.group.failed" => "С ошибкой",
        "checks.group.other" => "Пропущены и прочие",
        "checks.group.passed" => "Пройдены",
        "checks.group.running" => "Выполняются",
        "checks.rerunFailed" => "Перезапустить упавшие",
        "checks.showQuiet" => "Показать ещё {count} (пройдены, пропущены)",
        "commits.all" => "Все коммиты",
        "commits.aria" => "Показанные коммиты: {commits}",
        "commits.count" => "Коммитов: {count}",
        "commits.failed" => "Не удалось загрузить коммиты",
        "commits.loading" => "Загрузка коммитов…",
        "commits.missing" => "Выбранные коммиты больше не входят в список",
        "commits.notLinear" => "Эти коммиты не лежат на одной линии истории",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Удерживайте Shift, чтобы выбрать несколько коммитов подряд",
        "commits.showAll" => "Показать все коммиты",
        "commits.truncatedNewest" => "Показаны только последние {count} коммитов",
        "commits.truncatedOldest" => "Показаны только первые {count} коммитов",
        "connection.detail" => "Сведения Git и запросов на изменение могут быть устаревшими",
        "connection.title" => "Обновление состояния остановлено",
        "creation.base" => "Основа",
        "creation.branch" => "Ветка",
        "creation.cancel" => "Отмена",
        "creation.checkout" => "Извлечь файлы",
        "creation.details" => "Подробнее",
        "creation.error" => "Причина",
        "creation.failed" => "Не удалось создать рабочее дерево",
        "creation.fetch" => "Получение {branch}",
        "creation.head" => "Текущий HEAD",
        "creation.prepare" => "Создать ветку",
        "creation.rename" => "Переименовать",
        "creation.retry" => "Повторить",
        "creation.skip" => "Продолжить без рабочего дерева",
        "creation.stopped" => "Создание рабочего дерева остановлено",
        "creation.title" => "Создание рабочего дерева",
        "creation.useFetched" => "Использовать последнюю полученную версию",
        "creation.waiting" => "Сообщение будет отправлено после создания рабочего дерева",
        "diff.allFiles" => "Все файлы: {count}",
        "diff.allFilesLoading" => "Все файлы",
        "diff.badgeUncommitted" => "Без коммита",
        "diff.base.aria" => "Базовая ветка: {base}",
        "diff.base.automatic" => "По умолчанию",
        "diff.base.empty" => "Нет подходящих веток",
        "diff.base.loading" => "Чтение веток…",
        "diff.base.local" => "Локальные ветки",
        "diff.base.note" => {
            "Сравнение с базой слияния HEAD и выбранной ветки, включая изменения без коммита"
        }
        "diff.base.remote" => "Удалённые ветки",
        "diff.base.search" => "Поиск веток",
        "diff.base.uncommitted" => "Включая изменения без коммита",
        "diff.base.worktree" => "Начало рабочего дерева",
        "diff.baseMissing" => "Базовая ветка {base} не найдена; возможно, она удалена",
        "diff.baseUnrelated" => "У {base} нет общей истории с HEAD",
        "diff.binary" => "Двоичный файл; невозможно показать изменения",
        "diff.binaryLabel" => "Двоичный",
        "diff.collapseAll" => "Свернуть все файлы",
        "diff.copyPath" => "Копировать путь",
        "diff.deletedFile" => "Удалено",
        "diff.empty" => "Нет изменений",
        "diff.error" => "Не удалось прочитать изменения",
        "diff.expandAll" => "Развернуть все файлы",
        "diff.expandDown" => "Показать {count} строк ниже",
        "diff.expandUp" => "Показать {count} строк выше",
        "diff.fileTooLarge" => "Файл слишком большой для отображения",
        "diff.fileTree" => "Дерево файлов",
        "diff.filterConfigFailed" => {
            "Не удалось полностью прочитать настройки фильтров Git. Сравнение не выполнено. Проверьте настройки Git и ограничение вывода, затем повторите попытку."
        }
        "diff.filterFiles" => "Фильтр файлов…",
        "diff.hideFileTree" => "Скрыть дерево файлов",
        "diff.largeCollapsed" => "Большой файл: свёрнуто изменённых строк — {count}",
        "diff.loading" => "Чтение изменений…",
        "diff.moreActions" => "Другие действия для {name}",
        "diff.moreOptions" => "Другие параметры просмотра",
        "diff.moveFileTreeRight" => "Переместить дерево файлов вправо",
        "diff.newFile" => "Новый файл",
        "diff.noForkPoint" => {
            "Не найдена точка ответвления этой ветки; выберите базовую ветку или другую область"
        }
        "diff.noMatchingFiles" => "Нет подходящих файлов",
        "diff.nowrap" => "Не переносить длинные строки",
        "diff.omitted" => "Не показано ещё неотслеживаемых файлов: {count}",
        "diff.openFileInBrowser" => "Посмотреть файл в браузере",
        "diff.openFileInSidebar" => "Открыть весь файл в боковой панели",
        "diff.refresh" => "Обновить изменения",
        "diff.renamed" => "Переименован из {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Изменить ширину дерева файлов",
        "diff.scope.branch" => "Ветка",
        "diff.scope.staged" => "В индексе",
        "diff.scope.uncommitted" => "Без коммита",
        "diff.scope.unstaged" => "Не в индексе",
        "diff.scopeNote.staged" => "Сравнение индекса с HEAD",
        "diff.scopeNote.uncommitted" => "Сравнение с HEAD, включая неотслеживаемые файлы",
        "diff.scopeNote.unstaged" => "Сравнение с индексом, включая неотслеживаемые файлы",
        "diff.showFileTreeLeft" => "Показать дерево файлов слева",
        "diff.split" => "Показать рядом",
        "diff.splitAria" => "Рядом",
        "diff.stale" => {
            "В локальной ветке {count} неотправленных коммитов; показаны изменения из запроса"
        }
        "diff.tab" => "Изменения",
        "diff.tabNumbered" => "Изменения в #{number}",
        "diff.tooLarge" => "Изменения слишком велики для отображения здесь",
        "diff.unchanged" => "Неизменённых строк: {count}",
        "diff.unchangedRest" => "Остальные неизменённые строки",
        "diff.unified" => "Показать в один столбец",
        "diff.useAutomaticBase" => "Использовать базовую ветку по умолчанию",
        "diff.viewInBrowser" => "Посмотреть в браузере",
        "diff.wrap" => "Переносить длинные строки",
        "diff.wrapAria" => "Переносить строки",
        "duration.hours" => "{hours} ч {minutes} мин",
        "duration.minutes" => "{minutes} мин {seconds} с",
        "duration.seconds" => "{seconds} с",
        "filterLens.aria" => "Линза-фильтр",
        "filterLens.chosenAria" => "Линза-фильтр: {lens}",
        "filterLens.clear" => "Убрать линзу",
        "filterLens.failed" => "Линза «{lens}» не завершилась: {message}",
        "filterLens.folded" => "Свёрнуто изменений, не связанных с «{lens}»: {count}",
        "filterLens.heading" => "Линзы-фильтры",
        "filterLens.interrupted" => "Линза «{lens}» прервалась, не завершившись",
        "filterLens.label" => "Линза",
        "filterLens.none" => "Без линзы",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "Линза «{lens}» удалена",
        "filterLens.stale" => {
            "Изменения прочитаны заново; обновите, чтобы отфильтровать их по «{lens}»"
        }
        "filterLens.unfold" => "Показать",
        "fold.less" => "Свернуть",
        "fold.more" => "Показать ещё {count}",
        "fold.name" => "{label} (запросы на изменение)",
        "header.attention" => "Запросы на изменение этого сеанса требуют внимания",
        "issues.aria" => "Открыть задачу {label}: {title}",
        "issues.label" => "Связанные задачи",
        "issues.more" => " и другие",
        "issues.separator" => ", ",
        "lens.all" => "Все",
        "lens.aria" => "Слой проверки",
        "lens.empty" => "Нет файлов для показа",
        "lens.implementation" => "Реализация",
        "lens.interface" => "Интерфейс",
        "lens.menuAria" => "Слой проверки: {lens}",
        "lens.test" => "Тесты",
        "lens.testHidden" => "Тестовые файлы скрыты",
        "list.more" => "Ещё запросов на изменение: {count}",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "В собственном рабочем дереве",
        "missing.kept" => {
            "Рабочее дерево ветки {branch} можно восстановить на прежнем месте. Изменения без коммита, существовавшие до удаления, восстановить нельзя"
        }
        "missing.leave" => "Продолжить в проекте",
        "missing.recreated" => {
            "Ветка {branch} тоже удалена. Она будет создана заново из исходного коммита рабочего дерева, без последующих коммитов и изменений без коммита"
        }
        "missing.restore" => "Восстановить рабочее дерево",
        "missing.title" => "Рабочее дерево недоступно",
        "missing.unknown" => {
            "Восстановление не завершено, ветка {branch} недоступна для проверки. Устраните ошибку и повторите попытку или продолжите в проекте"
        }
        "missing.waiting" => {
            "Сообщение будет отправлено после восстановления рабочего дерева или продолжения в проекте"
        }
        "nameDialog.auto" => "Использовать созданное имя",
        "nameDialog.cancel" => "Отмена",
        "nameDialog.close" => "Закрыть",
        "nameDialog.confirm" => "Сохранить",
        "nameDialog.field" => "Имя ветки",
        "nameDialog.hint" => {
            "Первое сообщение создаст эту ветку от {branch}; каталог рабочего дерева получит то же имя"
        }
        "nameDialog.hintHead" => {
            "Первое сообщение создаст эту ветку от текущего HEAD; каталог рабочего дерева получит то же имя"
        }
        "nameDialog.prefixOnly" => "Введите имя после префикса",
        "nameDialog.retry" => "Повторить",
        "nameDialog.retryTitle" => "Переименовать ветку",
        "nameDialog.title" => "Назвать новую ветку",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Показать причину",
        "restoration.prepare" => "Подготовить рабочее дерево",
        "restoration.title" => "Восстановление рабочего дерева",
        "retry" => "Повторить",
        "review.addComment" => "Добавить комментарий",
        "review.addToInput" => "Добавить в поле ввода",
        "review.approve" => "Одобрить",
        "review.browserDraft" => "Черновик в браузере",
        "review.browserDrafts" => {
            "Черновики комментариев ({count}) сохранены только в этом браузере и не входят в вашу ожидающую проверку на {forge}. Сначала добавьте их в проверку или удалите."
        }
        "review.cancel" => "Отмена",
        "review.close" => "Закрыть",
        "review.comment" => "Оставьте комментарий…",
        "review.commentOnly" => "Комментарий",
        "review.confirmRetry" => "Проверено; разрешить повторную отправку",
        "review.decisionsLimited" => {
            "{forge} позволяет только комментировать этот {noun}, но не одобрять его и не запрашивать изменения."
        }
        "review.discard" => "Отменить проверку",
        "review.discardConfirm" => {
            "Отменить ожидающую проверку и её комментарии ({count})? Это действие необратимо."
        }
        "review.discarded" => "Проверка отменена",
        "review.discarding" => "Отмена…",
        "review.done" => "Готово",
        "review.drafts" => "Ожидающие комментарии ({count})",
        "review.edit" => "Изменить",
        "review.failed" => "Ошибка отправки: {message}",
        "review.hostActions" => "Действия с комментарием {forge}",
        "review.inputFailed" => "Не удалось добавить ссылку. Повторите попытку позже.",
        "review.loadFailed" => "Не удалось прочитать черновики. Проверьте хранилище браузера.",
        "review.outdated" => "Код обновлён",
        "review.pending" => "Ожидает отправки",
        "review.publish" => "Опубликовать отдельный комментарий",
        "review.published" => "Опубликовано на {forge}",
        "review.publishing" => "Публикация…",
        "review.queue" => "Добавить в проверку",
        "review.quoted" => "Добавлено в поле ввода",
        "review.range" => "Комментарий к {range}",
        "review.recheck" => "Открыть на {forge}",
        "review.recordActions" => "Действия с комментарием к {range}",
        "review.recordRemoved" => "Убрано",
        "review.remove" => "Удалить",
        "review.removeRecord" => "Убрать",
        "review.requestChanges" => "Запросить изменения",
        "review.saveFailed" => "Не удалось сохранить черновик. Проверьте хранилище браузера.",
        "review.selectLine" => "Выбрать строку {line}",
        "review.stale" => "В {noun} появились новые коммиты. Обновите и выберите строки заново.",
        "review.startReview" => "Начать проверку",
        "review.submit" => "Отправить проверку",
        "review.submitted" => "Проверка отправлена",
        "review.submitting" => "Отправка…",
        "review.summary" => "Итог проверки…",
        "review.summaryRequired" => "Чтобы запросить изменения, добавьте итоговый комментарий.",
        "review.unknown" => {
            "Результат отправки неизвестен. Проверьте {forge} перед повторной публикацией."
        }
        "review.unsupported" => "Этот сервис не поддерживает отправку проверок.",
        "reviewPage.addToChat" => "Добавить в чат",
        "reviewPage.addToChatFailed" => "Не удалось добавить в чат",
        "reviewPage.addedToChat" => "Добавлено в чат",
        "reviewPage.back" => "Назад к списку",
        "reviewPage.chat.headline" => "Ревью {name}",
        "reviewPage.chat.mismatch" => {
            "Рабочая область не является копией {repository}, поэтому Agent не может прочитать код этого запроса на изменение."
        }
        "reviewPage.chat.new" => "Новый разговор",
        "reviewPage.chat.openMain" => "Открыть в основном окне",
        "reviewPage.chat.prompt.checks" => "Объяснить неудачные проверки",
        "reviewPage.chat.prompt.review" => "Провести ревью этого запроса",
        "reviewPage.chat.prompt.test" => "Получить ветку и запустить связанные тесты",
        "reviewPage.chat.reference" => "Запрос на изменение {name}: {title}\\n{url}",
        "reviewPage.chat.stageFailed" => "Не удалось связать запрос на изменение с разговором",
        "reviewPage.chat.unavailable" => "Разговор недоступен",
        "reviewPage.chat.workspaceFailed" => {
            "Не удалось открыть это рабочее пространство: {message}"
        }
        "reviewPage.chatQuotes" => "Цитат к отправке: {count}",
        "reviewPage.copyTitle" => "Копировать заголовок",
        "reviewPage.countAria" => "Запросов на изменение, ожидающих вашего ревью: {count}",
        "reviewPage.created" => "Создан {time}",
        "reviewPage.description" => "Описание",
        "reviewPage.descriptionEmpty" => "Нет описания",
        "reviewPage.descriptionFailed" => "Не удалось прочитать описание: {message}",
        "reviewPage.empty.search" => "Нет подходящих запросов на изменение",
        "reviewPage.empty.section" => "Нет запросов на изменение",
        "reviewPage.filter" => "Фильтр",
        "reviewPage.filter.allRepositories" => "Все репозитории",
        "reviewPage.filter.back" => "Назад",
        "reviewPage.filter.compact" => "Компактный",
        "reviewPage.filter.detailed" => "Подробный",
        "reviewPage.filter.directOnly" => "Только запросы лично мне",
        "reviewPage.filter.repository" => "Репозиторий",
        "reviewPage.filter.requests" => "Запросы ревью",
        "reviewPage.filter.teamRequests" => "Включать запросы командам",
        "reviewPage.filter.view" => "Вид",
        "reviewPage.hideList" => "Скрыть список",
        "reviewPage.hint.approved" => "Одобрено",
        "reviewPage.hint.approvedByYou" => "Вы одобрили",
        "reviewPage.hint.changesRequested" => "Запрошены изменения",
        "reviewPage.hint.rerequested" => "Вы запросили изменения · Ревью запрошено снова",
        "reviewPage.hint.team" => "Команда {team}",
        "reviewPage.issuesMore" => "и ещё {count}",
        "reviewPage.issuesMoreTruncated" => "и ещё {count}+",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "Все метки: {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "Не удалось прочитать список {host}: {message}",
        "reviewPage.loadFailed" => "Не удалось прочитать запрос на изменение",
        "reviewPage.loading" => "Чтение списков",
        "reviewPage.markdown.code" => "Код",
        "reviewPage.markdown.copied" => "Скопировано",
        "reviewPage.markdown.copy" => "Копировать",
        "reviewPage.markdown.footnotes" => "Сноски",
        "reviewPage.markdown.unwrap" => "Не переносить строки",
        "reviewPage.markdown.wrap" => "Переносить строки",
        "reviewPage.more" => "Другие действия",
        "reviewPage.noHosts" => "Ни один хостинг кода не выводит запросы на изменение",
        "reviewPage.noHostsHint" => {
            "Включите компонент GitHub, чтобы видеть запросы на изменение, ожидающие вашего ревью, созданные вами и с вашим участием."
        }
        "reviewPage.notFound" => "Запрос на изменение не существует или у вас нет доступа",
        "reviewPage.openUrl" => "Открыть {url}",
        "reviewPage.panel" => "Код-ревью",
        "reviewPage.quoteToChat" => "Цитировать в чате",
        "reviewPage.refresh" => "Обновить состояние",
        "reviewPage.requestReview" => "Запросить ревью",
        "reviewPage.search" => "Поиск или ссылка на запрос на изменение",
        "reviewPage.section.authored" => "Созданы мной",
        "reviewPage.section.involved" => "С моим участием",
        "reviewPage.section.reviewRequested" => "Ожидают моего ревью",
        "reviewPage.select" => "Выберите запрос на изменение",
        "reviewPage.selectHint" => {
            "Выберите его в списке или вставьте ссылку на запрос в поле поиска."
        }
        "reviewPage.showAll" => "Показать все {count}",
        "reviewPage.showList" => "Показать список",
        "reviewPage.signIn" => "Войдите в {host}, чтобы увидеть свои запросы на изменение",
        "reviewPage.status" => "Состояние",
        "reviewPage.streamFailed" => "Соединение списка прервано",
        "reviewPage.tab.changes" => "Изменения",
        "reviewPage.tab.chat" => "Чат",
        "reviewPage.tab.summary" => "Обзор",
        "reviewPage.tabs" => "Сведения о запросе на изменение",
        "reviewPage.title" => "Код-ревью",
        "reviewPage.truncated" => "Ещё {count} не показаны",
        "reviewPage.unrecognized" => "DSH не распознаёт хост этой ссылки",
        "reviewPage.unrecognizedHint" => {
            "Здесь открываются только хосты, которые обслуживает включённый компонент хостинга кода."
        }
        "reviewPage.updated" => "Обновлён {time}",
        "reviewers.approved" => "Одобрено",
        "reviewers.bot" => "Бот",
        "reviewers.changesRequested" => "Нужны правки",
        "reviewers.codeOwner" => "Владелец кода",
        "reviewers.commented" => "Прокомментировал",
        "reviewers.dismissed" => "Отклонено",
        "reviewers.empty" => "Нет подходящих участников",
        "reviewers.loadFailed" => "Не удалось получить список участников",
        "reviewers.loading" => "Загрузка участников",
        "reviewers.none" => "Ревьюеров пока нет",
        "reviewers.older" => "До последнего коммита",
        "reviewers.pending" => "Ожидает",
        "reviewers.requestMore" => "Запросить ревью у другого участника…",
        "reviewers.rerequestAria" => "Снова запросить ревью у {login}",
        "reviewers.search" => "Поиск участников",
        "reviewers.suggested" => "Предложен",
        "reviewers.team" => "Команда",
        "reviewers.truncated" => "Показаны не все ревьюеры; откройте запрос, чтобы увидеть всех",
        "settings.readOnly" => "В этом развёртывании настройки сохраняются только для чтения.",
        "settings.retainOnArchive.description" => {
            "Если включено, при архивации сессии созданное ею рабочее дерево сохраняется; если выключено, чистое рабочее дерево без ссылок удаляется, а ветка и коммиты остаются."
        }
        "settings.retainOnArchive.title" => "Сохранять рабочие деревья при архивации",
        "settings.save" => "Сохранить",
        "settings.saveFailed" => {
            "Развёртывание не приняло эти значения; они оставлены для исправления."
        }
        "settings.saving" => "Сохранение…",
        "settings.unavailable" => "Настройки рабочего дерева недоступны.",
        "signin.copy" => "Копировать команду входа",
        "signin.copyShort" => "Копировать",
        "signin.title" => "Войдите на {host}",
        "signin.unavailable" => "Не удаётся прочитать запросы на изменение на {host}",
        "stream.failed" => "Не удалось загрузить панель запросов на изменение",
        "tab.title" => "Запросы на изменение",
        "tests.hide" => "Скрыть тестовые файлы",
        "tests.hideHint" => {
            "Скрывает тесты, снимки, файлы локализации, lock-файлы и сгенерированные файлы"
        }
        "thread.author" => "Автор",
        "thread.back" => "Назад к изменениям",
        "thread.bot" => "бот",
        "thread.close" => "Закрыть список обсуждений",
        "thread.codeBlock" => "Блок кода",
        "thread.collapse" => "Свернуть",
        "thread.commentActions" => "Действия с комментарием {author}",
        "thread.copied" => "Скопировано",
        "thread.copy" => "Копировать",
        "thread.deleteConfirm" => "Удалить этот комментарий?",
        "thread.deleteLast" => {
            "Удалить этот комментарий? Он единственный в обсуждении, поэтому обсуждение тоже будет удалено."
        }
        "thread.deletedAuthor" => "Удалённая учётная запись",
        "thread.deleting" => "Удаление…",
        "thread.editAria" => "Изменить комментарий",
        "thread.elsewhereTag" => "Нет в выбранных коммитах",
        "thread.empty" => "Обсуждений ревью пока нет",
        "thread.expand" => "Развернуть",
        "thread.fileLevel" => "Обсуждение файла",
        "thread.filter.all" => "Все",
        "thread.filter.resolved" => "Решённые",
        "thread.filter.unresolved" => "Нерешённые",
        "thread.filterAria" => "Фильтр обсуждений",
        "thread.footnotes" => "Сноски",
        "thread.hideOriginal" => "Скрыть файл в том коммите",
        "thread.inputFailed" => {
            "Не удалось добавить обсуждение в поле ввода; повторите попытку позже"
        }
        "thread.list" => "Обсуждения",
        "thread.listAria" => "Обсуждения ревью, всего {count}",
        "thread.loadFailed" => "Не удалось прочитать обсуждения {forge}: {message}",
        "thread.next" => "Перейти к следующему нерешённому обсуждению",
        "thread.none" => "Нет обсуждений, подходящих под фильтр",
        "thread.onCommit" => "в {commit}",
        "thread.openAll" => "Открыть на {forge}",
        "thread.openOnHost" => "Открыть на {forge}",
        "thread.originalFailed" => "Не удалось прочитать файл в том коммите: {message}",
        "thread.originalLoading" => "Чтение файла в том коммите…",
        "thread.originally" => "Изначально {range}",
        "thread.outdatedSection" => {
            "Устаревших обсуждений: {count}. Их код изменили более поздние коммиты"
        }
        "thread.outdatedTag" => "Устарело",
        "thread.replies" => "Ответов: {count}",
        "thread.reply" => "Ответить",
        "thread.replyActions" => "Варианты ответа",
        "thread.replyPlaceholder" => "Ответить…",
        "thread.resolve" => "Отметить как решённое",
        "thread.resolvedRow" => "Решённое обсуждение · {author}",
        "thread.save" => "Сохранить",
        "thread.saving" => "Сохранение…",
        "thread.treeCount" => "Нерешённых обсуждений: {count}",
        "thread.truncated" => "Обсуждений слишком много; показаны первые {count}",
        "thread.unresolve" => "Снять отметку о решении",
        "thread.unresolvedAria" => "В {name} нерешённых обсуждений: {count}. Перейти к следующему",
        "thread.unresolvedCount" => "Нерешённых: {count}",
        "thread.unwrap" => "Не переносить строки",
        "thread.viewOriginal" => "Открыть файл в том коммите",
        "thread.wrap" => "Переносить строки",
        "thread.writeFailed" => "{forge} не применил изменение: {message}",
        "thread.writeStale" => {
            "В {noun} появились новые коммиты. Обсуждения будут прочитаны заново для нового head; проверьте их и повторите попытку."
        }
        "thread.writeUnknown" => {
            "Не удалось подтвердить, применил ли {forge} изменение. Обсуждения читаются заново; проверьте их перед повторной попыткой."
        }
        "thread.writeUnsupported" => "Этот сервис не поддерживает изменение обсуждений отсюда.",
        "time.days" => "{n} дн назад",
        "time.finished" => "{state} · {time}",
        "time.hours" => "{n} ч назад",
        "time.minutes" => "{n} мин назад",
        "time.months" => "{n} мес назад",
        "time.now" => "только что",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}мин",
        "time.short.months" => "{n}mo",
        "time.short.now" => "сейчас",
        "time.short.years" => "{n}y",
        "time.years" => "{n} г назад",
        "toast.actionUnknown" => {
            "Не удалось подтвердить, применено ли действие для {name}. Проверьте это в браузере, прежде чем пробовать снова."
        }
        "toast.archiveCleanupFailed" => {
            "Архивировано; не удалось удалить рабочее дерево. Ветка сохранена. Проверьте рабочее дерево."
        }
        "toast.archiveCleanupScheduled" => "Архивировано; рабочее дерево будет удалено",
        "toast.branchUpdateFailed" => "Не удалось обновить ветку: {message}",
        "toast.branchUpdateStale" => {
            "В {name} появились новые коммиты. Проверьте их перед обновлением."
        }
        "toast.branchUpdated" => "Начато обновление ветки {name}",
        "toast.branchesFailed" => "Не удалось прочитать ветки",
        "toast.copied" => "Ссылка скопирована",
        "toast.copyFailed" => "Не удалось скопировать",
        "toast.expandFailed" => "Не удалось показать неизменённые строки: {message}",
        "toast.expandStale" => {
            "Файл изменился после чтения изменений; обновите перед разворачиванием"
        }
        "toast.leaveFailed" => "Не удалось перейти в каталог проекта; повторите попытку",
        "toast.markReadyFailed" => "Не удалось отметить готовность: {message}",
        "toast.markedReady" => "{name} готов к ревью",
        "toast.mergeFailed" => "Не удалось объединить: {message}",
        "toast.mergeStale" => "В {name} есть новые коммиты; проверьте их перед слиянием",
        "toast.merged" => "{name} объединён",
        "toast.pathCopied" => "Путь скопирован",
        "toast.promptFailed" => "Не удалось отправить сообщение",
        "toast.prompted" => "Отправлено: {text}",
        "toast.refreshFailed" => "Не удалось обновить",
        "toast.removeFailed" => "Не удалось удалить",
        "toast.removed" => "{name} удалён из этого сеанса",
        "toast.rerunFailed" => "Не удалось перезапустить проверки: {message}",
        "toast.rerunRequested" => "Запрошен перезапуск проверок {name}",
        "toast.rerunStale" => {
            "В {name} появились новые коммиты. Посмотрите проверки нового коммита перед перезапуском."
        }
        "toast.restoreFailed" => "Не удалось восстановить рабочее дерево: {message}",
        "toast.restored" => "Рабочее дерево восстановлено",
        "toast.reviewRequestFailed" => "Не удалось запросить ревью: {message}",
        "toast.reviewRequested" => "Запрошено ревью {name} у {login}",
        "toast.undo" => "Отменить",
        "toast.undoFailed" => "Не удалось отменить",
        "toast.worktreeFailed" => "Не удалось изменить настройку рабочего дерева",
        "toast.worktreeStarted" => "Сеанс уже начат, переключение на рабочее дерево недоступно",
        "viewed.aria" => "Отметить {name} как просмотренный",
        "viewed.changed" => "Изменён после просмотра",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Все файлы в ней просмотрены",
        "viewed.hint" => "V переключает текущий файл",
        "viewed.hintHost" => "Сохраняется на {forge} · V переключает текущий файл",
        "viewed.label" => "Просмотрено",
        "viewed.progress" => "Просмотрено {viewed} из {total}",
        "viewed.progressAria" => "Просмотренные файлы",
        "viewed.readFailed" => {
            "Не удалось прочитать отметки о просмотре с {forge}, поэтому файлы нельзя отметить: {message}"
        }
        "viewed.saveFailed" => "Не удалось сохранить отметку о просмотре",
        "viewed.saving" => "Сохранение на {forge}…",
        "viewed.syncFailed" => "Не удалось сохранить отметку о просмотре на {forge}: {message}",
        "viewed.syncStale" => {
            "В {noun} появились новые коммиты, поэтому отметка о просмотре не сохранена. Обновите и отметьте файл снова."
        }
        "viewed.syncUnknown" => {
            "Не удалось подтвердить, что отметка о просмотре сохранена: {message}. Обновите, чтобы увидеть фактическое состояние."
        }
        "viewed.unavailable" => "Не удалось прочитать отметки о просмотре с {forge}",
        "worktree.base" => "На основе {branch}",
        "worktree.baseHead" => "На основе текущего HEAD",
        "worktree.blocked.outside-writable-root" => {
            "Данные Git находятся вне доступных для записи каталогов, например когда рабочая область сама является рабочим деревом; создание рабочего дерева пока недоступно"
        }
        "worktree.blocked.read-only" => {
            "Сеанс только для чтения не может использовать рабочее дерево"
        }
        "worktree.currentBranch" => "Текущая",
        "worktree.currentBranchTip" => "Текущая ветка: {branch}",
        "worktree.detachedTip" => "Вне ветки · {commit}",
        "worktree.hint" => {
            "Запустить сеанс в отдельном рабочем дереве: при отправке будет создана ветка на основе выбранной, а изменения и коммиты не затронут каталог проекта"
        }
        "worktree.label" => "Новое рабочее дерево",
        "worktree.name.add" => "Назвать новую ветку…",
        "worktree.name.auto" => "Создаётся автоматически",
        "worktree.name.label" => "Имя новой ветки",
        "worktree.namedTip" => "Новая ветка {name} от {branch}",
        "worktree.namedTipHead" => "Новая ветка {name} от текущего HEAD",
        "worktree.pinned" => "Текущая ветка и ветки по умолчанию удалённых репозиториев",
        "worktree.remoteDefault" => "По умолчанию на удалённом",
        "worktree.remoteGroup" => "Удалённый · {remote}",
        _ => return None,
    })
}

fn pt(key: &str) -> Option<&'static str> {
    Some(match key {
        "annotation.hidden" => "Mais {count} anotações deste arquivo não são mostradas",
        "annotation.outdated" => "Anotações em uma alteração anterior · {count}",
        "branch.behind" => "Atrás de {base}",
        "branch.changed" => "Chegaram novos commits. Revise-os e abra este menu novamente.",
        "branch.confirm" => "Confirmar atualização",
        "branch.linked" => "Árvore de trabalho: {path}",
        "branch.method.merge" => "Atualizar com commit de merge",
        "branch.method.rebase" => "Atualizar com rebase",
        "branch.missing" => "Árvore de trabalho indisponível: {path}",
        "branch.note.merge" => "Adiciona um commit de merge ao branch",
        "branch.note.rebase" => "Faz rebase dos commits do branch sobre {base}, reescrevendo-os",
        "branch.project" => "Diretório do projeto: {path}",
        "branch.update" => "Atualizar branch",
        "branch.updateTitle" => "Atualizar {head} com os novos commits de {base}",
        "branch.worktree" => "Árvore de trabalho (a partir de {base}): {path}",
        "branchName.at" => "Um branch não pode se chamar “@”",
        "branchName.at-brace" => "Nomes de branch não podem conter “@{”",
        "branchName.character" => "Nomes de branch não podem conter ~ ^ : ? * [ nem \\",
        "branchName.dot-segment" => "Nenhuma parte entre barras pode começar com “.”",
        "branchName.double-dot" => "Nomes de branch não podem conter “..”",
        "branchName.double-slash" => "Nomes de branch não podem conter “//”",
        "branchName.empty" => "Digite um nome de branch",
        "branchName.exists" => "Já existe um branch chamado {name}",
        "branchName.invalid" => "O Git não aceita este nome de branch",
        "branchName.leading-dash" => "Nomes de branch não podem começar com “-”",
        "branchName.leading-slash" => "Nomes de branch não podem começar com “/”",
        "branchName.lock-segment" => "Nenhuma parte entre barras pode terminar com “.lock”",
        "branchName.space" => "Nomes de branch não podem conter espaços",
        "branchName.trailing-dot" => "Nomes de branch não podem terminar com “.”",
        "branchName.trailing-slash" => "Nomes de branch não podem terminar com “/”",
        "change.actions" => "Ações de {name}",
        "change.check.queued" => "Na fila",
        "change.check.running" => "Em andamento",
        "change.checks.cancelled" => "{count} canceladas",
        "change.checks.failed" => "{count} falharam",
        "change.checks.loadFailed" => "Não foi possível carregar mais verificações: {message}",
        "change.checks.loading" => "Carregando mais verificações",
        "change.checks.other" => "{count} outras",
        "change.checks.passed" => "{count} aprovadas",
        "change.checks.retry" => "Tentar carregar verificações novamente",
        "change.checks.running" => "{count} em andamento",
        "change.checks.truncated" => "{count} verificações carregadas; há mais",
        "change.ci.cancelled" => "{count} verificações canceladas",
        "change.ci.failed" => "{count} verificações falharam",
        "change.ci.failedUnlisted" => "As verificações falharam",
        "change.ci.none" => "Sem verificações",
        "change.ci.passed" => "Verificações aprovadas",
        "change.ci.running" => "Verificações em andamento",
        "change.collapse" => "Recolher {name}",
        "change.copy" => "Copiar link da solicitação",
        "change.expand" => "Expandir {name}",
        "change.failure.notFound" => "A solicitação não existe ou não está acessível",
        "change.failure.rateLimited" => {
            "O host de código está limitando as solicitações; nova tentativa em breve"
        }
        "change.failure.unauthenticated" => "Entre para ver o status",
        "change.failure.unavailable" => "Não foi possível ler o status da solicitação",
        "change.flag.changesRequested" => "Alterações solicitadas",
        "change.flag.conflicting" => "Conflitos",
        "change.flag.draft" => "Rascunho",
        "change.markReady" => "Pronta para revisão",
        "change.merge" => "Mesclar",
        "change.merge.conflicting" => "Conflitos com {base}",
        "change.merge.mergeable" => "Sem conflitos",
        "change.merge.unknown" => "Verificando conflitos",
        "change.mergeChanged" => "Há novos commits. Revise-os antes de reabrir o menu de merge",
        "change.mergeConfirm" => "Confirmar merge",
        "change.mergeMethod.merge" => "Criar um commit de merge",
        "change.mergeMethod.rebase" => "Rebase e merge",
        "change.mergeMethod.squash" => "Mesclar com squash",
        "change.mergeNote.merge" => "Manter todos os commits e adicionar um commit de merge",
        "change.mergeNote.rebase" => "Reaplicar cada commit sobre {base}",
        "change.mergeNote.squash" => "Combinar todos os commits em um",
        "change.mergeTitle" => "Mesclar {name} em {base}",
        "change.mergedTo" => "Mesclada em {base}",
        "change.number" => "#{number}",
        "change.remove" => "Remover desta sessão",
        "change.review.approved" => "Aprovada",
        "change.review.changesRequested" => "Alterações solicitadas",
        "change.review.none" => "Nenhuma revisão solicitada",
        "change.review.required" => "Revisão necessária",
        "change.row.changes" => "Alterações",
        "change.row.checks" => "Verificações",
        "change.row.merge" => "Mesclar",
        "change.row.review" => "Revisão",
        "change.state.blocked" => "Precisa de atenção",
        "change.state.closed" => "Fechada",
        "change.state.draft" => "Rascunho",
        "change.state.merged" => "Mesclada",
        "change.state.open" => "Aberta",
        "change.state.unknown" => "Desconhecida",
        "change.stateAria" => "Status da solicitação: {state}",
        "change.threads" => "{count} conversas não resolvidas",
        "change.unserved" => {
            "O status de solicitações deste serviço de código ainda não é compatível"
        }
        "change.view" => "Abrir no navegador",
        "change.viewChanges" => "Ver alterações",
        "change.viewChangesAria" => {
            "Ver alterações de {name}: {added} linhas adicionadas e {deleted} removidas"
        }
        "changes.local.actions" => "Ações das alterações locais",
        "changes.local.create" => "Criar solicitação de alteração",
        "changes.local.prompt" => {
            "Crie uma solicitação de alteração para as alterações desta sessão"
        }
        "changes.local.summary" => "Alterações locais · {count} arquivos",
        "changes.local.title" => "Alterações locais",
        "changes.local.viewAria" => {
            "Alterações locais · {count} arquivos, {added} linhas adicionadas e {deleted} removidas"
        }
        "checkout.detached" => "Fora de uma branch",
        "checkout.failed" => "Não foi possível ler as informações do Git",
        "checkout.none" => "Este diretório não é um repositório Git",
        "checkout.project" => "Diretório do projeto",
        "checkout.projectActions" => "Ações da pasta do projeto",
        "checkout.restore" => "Restaurar",
        "checkout.worktree" => "Árvore de trabalho",
        "checkout.worktreeActions" => "Ações da pasta do worktree",
        "checkout.worktreeFrom" => "Árvore de trabalho · a partir de {base}",
        "checks.allPassed" => "Todas as {count} verificações passaram",
        "checks.group.cancelled" => "Canceladas",
        "checks.group.failed" => "Com falha",
        "checks.group.other" => "Ignoradas e outras",
        "checks.group.passed" => "Aprovadas",
        "checks.group.running" => "Em andamento",
        "checks.rerunFailed" => "Reexecutar com falha",
        "checks.showQuiet" => "Mostrar mais {count} (aprovadas, ignoradas)",
        "commits.all" => "Todos os commits",
        "commits.aria" => "Commits exibidos: {commits}",
        "commits.count" => "{count} commits",
        "commits.failed" => "Não foi possível carregar os commits",
        "commits.loading" => "Carregando commits…",
        "commits.missing" => "Os commits selecionados não estão mais incluídos",
        "commits.notLinear" => "Esses commits não estão em uma mesma linha do histórico",
        "commits.range" => "{from}…{to}",
        "commits.shiftHint" => "Segure Shift para selecionar commits consecutivos",
        "commits.showAll" => "Ver todos os commits",
        "commits.truncatedNewest" => "Apenas os {count} commits mais recentes estão listados",
        "commits.truncatedOldest" => "Apenas os {count} commits mais antigos estão listados",
        "connection.detail" => {
            "As informações do Git e das solicitações de alteração podem estar desatualizadas"
        }
        "connection.title" => "As atualizações de status pararam",
        "creation.base" => "Base",
        "creation.branch" => "Branch",
        "creation.cancel" => "Cancelar",
        "creation.checkout" => "Fazer checkout dos arquivos",
        "creation.details" => "Mais detalhes",
        "creation.error" => "Razão",
        "creation.failed" => "Não foi possível criar a árvore de trabalho",
        "creation.fetch" => "Obter {branch}",
        "creation.head" => "HEAD atual",
        "creation.prepare" => "Criar a branch",
        "creation.rename" => "Renomear",
        "creation.retry" => "Tentar novamente",
        "creation.skip" => "Continuar sem árvore de trabalho",
        "creation.stopped" => "Criação da árvore de trabalho interrompida",
        "creation.title" => "Criando a árvore de trabalho",
        "creation.useFetched" => "Usar a última versão obtida",
        "creation.waiting" => "A mensagem será enviada após a criação da árvore de trabalho",
        "diff.allFiles" => "Todos os {count} arquivos",
        "diff.allFilesLoading" => "Todos os arquivos",
        "diff.badgeUncommitted" => "Sem commit",
        "diff.base.aria" => "Branch base: {base}",
        "diff.base.automatic" => "Padrão",
        "diff.base.empty" => "Nenhuma branch correspondente",
        "diff.base.loading" => "Lendo branches…",
        "diff.base.local" => "Branches locais",
        "diff.base.note" => {
            "Comparação com a base de mesclagem de HEAD e da branch escolhida, incluindo alterações sem commit"
        }
        "diff.base.remote" => "Branches remotas",
        "diff.base.search" => "Pesquisar branches",
        "diff.base.uncommitted" => "Incluindo alterações sem commit",
        "diff.base.worktree" => "Início da árvore de trabalho",
        "diff.baseMissing" => "A branch base {base} não foi encontrada; ela pode ter sido excluída",
        "diff.baseUnrelated" => "{base} não compartilha histórico com HEAD",
        "diff.binary" => "Arquivo binário; não é possível mostrar as alterações",
        "diff.binaryLabel" => "Binário",
        "diff.collapseAll" => "Recolher todos os arquivos",
        "diff.copyPath" => "Copiar caminho",
        "diff.deletedFile" => "Excluído",
        "diff.empty" => "Sem alterações",
        "diff.error" => "Não foi possível ler as alterações",
        "diff.expandAll" => "Expandir todos os arquivos",
        "diff.expandDown" => "Expandir {count} linhas para baixo",
        "diff.expandUp" => "Expandir {count} linhas para cima",
        "diff.fileTooLarge" => "Este arquivo é grande demais para ser exibido",
        "diff.fileTree" => "Árvore de arquivos",
        "diff.filterConfigFailed" => {
            "Não foi possível ler todas as configurações de filtros do Git. A comparação não foi executada. Verifique as configurações do Git e o limite de saída e tente novamente."
        }
        "diff.filterFiles" => "Filtrar arquivos…",
        "diff.hideFileTree" => "Ocultar árvore de arquivos",
        "diff.largeCollapsed" => "Arquivo grande: {count} linhas alteradas recolhidas",
        "diff.loading" => "Lendo as alterações…",
        "diff.moreActions" => "Mais ações para {name}",
        "diff.moreOptions" => "Mais opções de exibição",
        "diff.moveFileTreeRight" => "Mover árvore de arquivos para a direita",
        "diff.newFile" => "Novo arquivo",
        "diff.noForkPoint" => {
            "Não foi encontrado o ponto de ramificação desta branch; escolha uma branch base ou outro escopo"
        }
        "diff.noMatchingFiles" => "Nenhum arquivo correspondente",
        "diff.nowrap" => "Não quebrar linhas longas",
        "diff.omitted" => "Outros {count} arquivos não rastreados não são exibidos",
        "diff.openFileInBrowser" => "Ver arquivo no navegador",
        "diff.openFileInSidebar" => "Abrir o arquivo inteiro na barra lateral",
        "diff.refresh" => "Atualizar alterações",
        "diff.renamed" => "Renomeado de {from}",
        "diff.renamedPath" => "{from} → {path}",
        "diff.resizeFileTree" => "Redimensionar árvore de arquivos",
        "diff.scope.branch" => "Branch",
        "diff.scope.staged" => "Na área de stage",
        "diff.scope.uncommitted" => "Sem commit",
        "diff.scope.unstaged" => "Fora da área de stage",
        "diff.scopeNote.staged" => "Comparação do índice com HEAD",
        "diff.scopeNote.uncommitted" => "Comparação com HEAD, incluindo arquivos não rastreados",
        "diff.scopeNote.unstaged" => "Comparação com o índice, incluindo arquivos não rastreados",
        "diff.showFileTreeLeft" => "Mostrar árvore de arquivos à esquerda",
        "diff.split" => "Mostrar lado a lado",
        "diff.splitAria" => "Lado a lado",
        "diff.stale" => {
            "A branch local tem {count} commits não enviados; são exibidas as alterações da solicitação"
        }
        "diff.tab" => "Alterações",
        "diff.tabNumbered" => "Alterações em #{number}",
        "diff.tooLarge" => "Estas alterações são grandes demais para serem exibidas aqui",
        "diff.unchanged" => "{count} linhas sem alterações",
        "diff.unchangedRest" => "Demais linhas sem alterações",
        "diff.unified" => "Mostrar em uma coluna",
        "diff.useAutomaticBase" => "Usar a branch base padrão",
        "diff.viewInBrowser" => "Ver no navegador",
        "diff.wrap" => "Quebrar linhas longas",
        "diff.wrapAria" => "Quebrar linhas",
        "duration.hours" => "{hours} h {minutes} min",
        "duration.minutes" => "{minutes} min {seconds} s",
        "duration.seconds" => "{seconds}s",
        "filterLens.aria" => "Lente de filtro",
        "filterLens.chosenAria" => "Lente de filtro: {lens}",
        "filterLens.clear" => "Remover lente",
        "filterLens.failed" => "A lente “{lens}” não terminou: {message}",
        "filterLens.folded" => "{count} alterações sem relação com “{lens}” recolhidas",
        "filterLens.heading" => "Lentes de filtro",
        "filterLens.interrupted" => "A lente “{lens}” parou antes de terminar",
        "filterLens.label" => "Lente",
        "filterLens.none" => "Nenhuma lente",
        "filterLens.progress" => "{done}/{total}",
        "filterLens.removed" => "A lente “{lens}” foi removida",
        "filterLens.stale" => {
            "As alterações foram lidas de novo; atualize para filtrá-las por “{lens}”"
        }
        "filterLens.unfold" => "Mostrar",
        "fold.less" => "Mostrar menos",
        "fold.more" => "Mostrar mais {count}",
        "fold.name" => "{label} (solicitações de alteração)",
        "header.attention" => "As solicitações de alteração desta sessão precisam de atenção",
        "issues.aria" => "Abrir issue {label}: {title}",
        "issues.label" => "Issues vinculadas",
        "issues.more" => " e outras",
        "issues.separator" => ", ",
        "lens.all" => "Todos",
        "lens.aria" => "Camada de revisão",
        "lens.empty" => "Nenhum arquivo para mostrar",
        "lens.implementation" => "Implementação",
        "lens.interface" => "Interface",
        "lens.menuAria" => "Camada de revisão: {lens}",
        "lens.test" => "Testes",
        "lens.testHidden" => "Os arquivos de teste estão ocultos",
        "list.more" => "Mais {count} solicitações de alteração",
        "list.stateChecks" => "{state} · {checks}",
        "list.worktree" => "Na sua própria árvore de trabalho",
        "missing.kept" => {
            "A árvore da branch {branch} pode ser restaurada no local original. Alterações sem commit anteriores à remoção não podem ser recuperadas"
        }
        "missing.leave" => "Continuar no projeto",
        "missing.recreated" => {
            "A branch {branch} também foi removida. Ela será recriada a partir do commit inicial da árvore, sem commits posteriores ou alterações sem commit"
        }
        "missing.restore" => "Restaurar árvore de trabalho",
        "missing.title" => "A árvore de trabalho está indisponível",
        "missing.unknown" => {
            "A restauração está incompleta e não é possível inspecionar a branch {branch}. Corrija o erro e tente novamente ou continue no projeto"
        }
        "missing.waiting" => {
            "A mensagem será enviada após restaurar a árvore ou continuar no projeto"
        }
        "nameDialog.auto" => "Usar um nome gerado",
        "nameDialog.cancel" => "Cancelar",
        "nameDialog.close" => "Fechar",
        "nameDialog.confirm" => "Salvar",
        "nameDialog.field" => "Nome do branch",
        "nameDialog.hint" => {
            "A primeira mensagem cria este branch a partir de {branch}; o diretório da árvore de trabalho recebe o mesmo nome"
        }
        "nameDialog.hintHead" => {
            "A primeira mensagem cria este branch a partir do HEAD atual; o diretório da árvore de trabalho recebe o mesmo nome"
        }
        "nameDialog.prefixOnly" => "Digite um nome depois do prefixo",
        "nameDialog.retry" => "Tentar novamente",
        "nameDialog.retryTitle" => "Renomear o branch",
        "nameDialog.title" => "Dar nome ao branch novo",
        "noun.mergeRequest" => "MR",
        "noun.pullRequest" => "PR",
        "reason.show" => "Ver o motivo",
        "restoration.prepare" => "Preparar a árvore de trabalho",
        "restoration.title" => "Restaurando a árvore de trabalho",
        "retry" => "Tentar novamente",
        "review.addComment" => "Adicionar comentário",
        "review.addToInput" => "Adicionar ao campo de entrada",
        "review.approve" => "Aprovar",
        "review.browserDraft" => "Rascunho do navegador",
        "review.browserDrafts" => {
            "{count} rascunhos de comentários estão salvos apenas neste navegador, não na sua revisão pendente do {forge}. Adicione-os à revisão ou exclua-os primeiro."
        }
        "review.cancel" => "Cancelar",
        "review.close" => "Fechar",
        "review.comment" => "Deixe um comentário…",
        "review.commentOnly" => "Comentar",
        "review.confirmRetry" => "Verificado; permitir reenvio",
        "review.decisionsLimited" => {
            "O {forge} permite comentar este {noun}, mas não aprová-lo nem solicitar alterações."
        }
        "review.discard" => "Descartar revisão",
        "review.discardConfirm" => {
            "Descartar sua revisão pendente e seus {count} comentários? Esta ação não pode ser desfeita."
        }
        "review.discarded" => "Revisão descartada",
        "review.discarding" => "Descartando…",
        "review.done" => "Concluído",
        "review.drafts" => "Comentários pendentes ({count})",
        "review.edit" => "Editar",
        "review.failed" => "Falha no envio: {message}",
        "review.hostActions" => "Opções de comentário do {forge}",
        "review.inputFailed" => {
            "Não foi possível adicionar a referência. Tente novamente mais tarde."
        }
        "review.loadFailed" => {
            "Não foi possível ler os rascunhos. Verifique o armazenamento do navegador."
        }
        "review.outdated" => "Código atualizado",
        "review.pending" => "Pendente",
        "review.publish" => "Publicar comentário individual",
        "review.published" => "Publicado no {forge}",
        "review.publishing" => "Publicando…",
        "review.queue" => "Adicionar à revisão",
        "review.quoted" => "Adicionado ao campo de entrada",
        "review.range" => "Comentar {range}",
        "review.recheck" => "Ver no {forge}",
        "review.recordActions" => "Ações do comentário em {range}",
        "review.recordRemoved" => "Removido",
        "review.remove" => "Excluir",
        "review.removeRecord" => "Remover",
        "review.requestChanges" => "Solicitar alterações",
        "review.saveFailed" => {
            "Não foi possível salvar o rascunho. Verifique o armazenamento do navegador."
        }
        "review.selectLine" => "Selecionar linha {line}",
        "review.stale" => "O {noun} tem novos commits. Atualize e selecione as linhas novamente.",
        "review.startReview" => "Iniciar revisão",
        "review.submit" => "Enviar revisão",
        "review.submitted" => "Revisão enviada",
        "review.submitting" => "Enviando…",
        "review.summary" => "Resumo da revisão…",
        "review.summaryRequired" => "Escreva um resumo da revisão para solicitar alterações.",
        "review.unknown" => {
            "O resultado do envio é desconhecido. Verifique o {forge} antes de publicar novamente."
        }
        "review.unsupported" => "Este serviço não oferece envio de revisões.",
        "reviewPage.addToChat" => "Adicionar à conversa",
        "reviewPage.addToChatFailed" => "Não foi possível adicionar à conversa",
        "reviewPage.addedToChat" => "Adicionado à conversa",
        "reviewPage.back" => "Voltar à lista",
        "reviewPage.chat.headline" => "Revisar {name}",
        "reviewPage.chat.mismatch" => {
            "O espaço de trabalho não é uma cópia de {repository}, então o Agent não consegue ler o código desta solicitação de alteração."
        }
        "reviewPage.chat.new" => "Nova conversa",
        "reviewPage.chat.openMain" => "Abrir na visão principal",
        "reviewPage.chat.prompt.checks" => "Explicar as verificações com falha",
        "reviewPage.chat.prompt.review" => "Revisar esta solicitação de alteração",
        "reviewPage.chat.prompt.test" => "Fazer checkout e executar os testes relacionados",
        "reviewPage.chat.reference" => "Solicitação de alteração {name}: {title}\\n{url}",
        "reviewPage.chat.stageFailed" => {
            "Não foi possível vincular a solicitação de alteração à conversa"
        }
        "reviewPage.chat.unavailable" => "Conversa indisponível",
        "reviewPage.chat.workspaceFailed" => {
            "Não foi possível abrir este espaço de trabalho: {message}"
        }
        "reviewPage.chatQuotes" => "{count} citações para enviar",
        "reviewPage.copyTitle" => "Copiar título",
        "reviewPage.countAria" => "{count} solicitações de alteração aguardam sua revisão",
        "reviewPage.created" => "Criada {time}",
        "reviewPage.description" => "Descrição",
        "reviewPage.descriptionEmpty" => "Sem descrição",
        "reviewPage.descriptionFailed" => "Não foi possível ler a descrição: {message}",
        "reviewPage.empty.search" => "Nenhuma solicitação de alteração corresponde",
        "reviewPage.empty.section" => "Nenhuma solicitação de alteração",
        "reviewPage.filter" => "Filtrar",
        "reviewPage.filter.allRepositories" => "Todos os repositórios",
        "reviewPage.filter.back" => "Voltar",
        "reviewPage.filter.compact" => "Compacta",
        "reviewPage.filter.detailed" => "Detalhada",
        "reviewPage.filter.directOnly" => "Somente pedidos feitos a mim",
        "reviewPage.filter.repository" => "Repositório",
        "reviewPage.filter.requests" => "Pedidos de revisão",
        "reviewPage.filter.teamRequests" => "Incluir pedidos a equipes",
        "reviewPage.filter.view" => "Visualização",
        "reviewPage.hideList" => "Ocultar lista",
        "reviewPage.hint.approved" => "Aprovada",
        "reviewPage.hint.approvedByYou" => "Você aprovou",
        "reviewPage.hint.changesRequested" => "Alterações solicitadas",
        "reviewPage.hint.rerequested" => "Você pediu alterações · Solicitado novamente",
        "reviewPage.hint.team" => "Equipe {team}",
        "reviewPage.issuesMore" => "e mais {count}",
        "reviewPage.issuesMoreTruncated" => "e mais {count}+",
        "reviewPage.labelSeparator" => ", ",
        "reviewPage.labelsAll" => "Todas as etiquetas: {labels}",
        "reviewPage.labelsMore" => "+{count}",
        "reviewPage.labelsMoreTruncated" => "+{count}+",
        "reviewPage.listFailed" => "Não foi possível ler a lista de {host}: {message}",
        "reviewPage.loadFailed" => "Não foi possível ler a solicitação de alteração",
        "reviewPage.loading" => "Lendo as listas",
        "reviewPage.markdown.code" => "Código",
        "reviewPage.markdown.copied" => "Copiado",
        "reviewPage.markdown.copy" => "Copiar",
        "reviewPage.markdown.footnotes" => "Notas de rodapé",
        "reviewPage.markdown.unwrap" => "Não quebrar linhas",
        "reviewPage.markdown.wrap" => "Quebrar linhas",
        "reviewPage.more" => "Mais ações",
        "reviewPage.noHosts" => "Nenhum serviço de código lista solicitações de alteração",
        "reviewPage.noHostsHint" => {
            "Ative o componente do GitHub para listar as solicitações de alteração que pedem sua revisão, que você criou e que envolvem você."
        }
        "reviewPage.notFound" => "A solicitação de alteração não existe ou você não tem acesso",
        "reviewPage.openUrl" => "Abrir {url}",
        "reviewPage.panel" => "Revisão de código",
        "reviewPage.quoteToChat" => "Citar na conversa",
        "reviewPage.refresh" => "Atualizar status",
        "reviewPage.requestReview" => "Solicitar revisão",
        "reviewPage.search" => "Pesquise ou cole um link de solicitação de alteração",
        "reviewPage.section.authored" => "Criadas por mim",
        "reviewPage.section.involved" => "Envolvem-me",
        "reviewPage.section.reviewRequested" => "Revisão solicitada",
        "reviewPage.select" => "Selecione uma solicitação de alteração",
        "reviewPage.selectHint" => {
            "Escolha uma na lista ou cole um link de solicitação de alteração na pesquisa."
        }
        "reviewPage.showAll" => "Mostrar todos os {count}",
        "reviewPage.showList" => "Mostrar lista",
        "reviewPage.signIn" => "Entre em {host} para listar suas solicitações de alteração",
        "reviewPage.status" => "Estado",
        "reviewPage.streamFailed" => "A conexão da lista terminou",
        "reviewPage.tab.changes" => "Alterações",
        "reviewPage.tab.chat" => "Conversa",
        "reviewPage.tab.summary" => "Resumo",
        "reviewPage.tabs" => "Detalhes da solicitação de alteração",
        "reviewPage.title" => "Revisão de código",
        "reviewPage.truncated" => "Mais {count} não listadas",
        "reviewPage.unrecognized" => "O DSH não reconhece o host deste link",
        "reviewPage.unrecognizedHint" => {
            "Aqui só abrem hosts atendidos por um componente de serviço de código ativado."
        }
        "reviewPage.updated" => "Atualizada {time}",
        "reviewers.approved" => "Aprovado",
        "reviewers.bot" => "Bot",
        "reviewers.changesRequested" => "Alterações pedidas",
        "reviewers.codeOwner" => "Dono do código",
        "reviewers.commented" => "Comentou",
        "reviewers.dismissed" => "Descartada",
        "reviewers.empty" => "Nenhuma pessoa corresponde",
        "reviewers.loadFailed" => "Não foi possível listar as pessoas",
        "reviewers.loading" => "Carregando pessoas",
        "reviewers.none" => "Ainda não há revisores",
        "reviewers.older" => "Anterior ao último commit",
        "reviewers.pending" => "Aguardando",
        "reviewers.requestMore" => "Pedir revisão a outra pessoa…",
        "reviewers.rerequestAria" => "Pedir revisão novamente a {login}",
        "reviewers.search" => "Pesquisar pessoas",
        "reviewers.suggested" => "Sugerido",
        "reviewers.team" => "Equipe",
        "reviewers.truncated" => {
            "Nem todos os revisores aparecem; abra a solicitação para ver todos"
        }
        "settings.readOnly" => "Esta implantação guarda as configurações apenas para leitura.",
        "settings.retainOnArchive.description" => {
            "Quando ativado, arquivar uma sessão mantém a árvore de trabalho que ela criou; quando desativado, uma árvore de trabalho limpa e sem referências é removida, e o ramo e os commits permanecem."
        }
        "settings.retainOnArchive.title" => "Manter árvores de trabalho ao arquivar",
        "settings.save" => "Salvar",
        "settings.saveFailed" => {
            "A implantação não aceitou estes valores; eles foram mantidos para correção."
        }
        "settings.saving" => "Salvando…",
        "settings.unavailable" => "As configurações da árvore de trabalho não estão disponíveis.",
        "signin.copy" => "Copiar comando de login",
        "signin.copyShort" => "Copiar",
        "signin.title" => "Entre em {host}",
        "signin.unavailable" => "Não é possível ler as solicitações de alteração em {host}",
        "stream.failed" => "Não foi possível carregar o painel de solicitações de alteração",
        "tab.title" => "Solicitações de alteração",
        "tests.hide" => "Ocultar arquivos de teste",
        "tests.hideHint" => {
            "Oculta testes, snapshots, arquivos de idioma, arquivos de bloqueio e arquivos gerados"
        }
        "thread.author" => "Autor",
        "thread.back" => "Voltar às alterações",
        "thread.bot" => "bot",
        "thread.close" => "Fechar a lista de discussões",
        "thread.codeBlock" => "Bloco de código",
        "thread.collapse" => "Recolher",
        "thread.commentActions" => "Ações do comentário de {author}",
        "thread.copied" => "Copiado",
        "thread.copy" => "Copiar",
        "thread.deleteConfirm" => "Excluir este comentário?",
        "thread.deleteLast" => {
            "Excluir este comentário? É o único da discussão, então a discussão também será excluída."
        }
        "thread.deletedAuthor" => "Conta excluída",
        "thread.deleting" => "Excluindo…",
        "thread.editAria" => "Editar comentário",
        "thread.elsewhereTag" => "Fora dos commits escolhidos",
        "thread.empty" => "Ainda não há discussões de revisão",
        "thread.expand" => "Expandir",
        "thread.fileLevel" => "Discussão do arquivo",
        "thread.filter.all" => "Todas",
        "thread.filter.resolved" => "Resolvidas",
        "thread.filter.unresolved" => "Não resolvidas",
        "thread.filterAria" => "Filtrar discussões",
        "thread.footnotes" => "Notas de rodapé",
        "thread.hideOriginal" => "Ocultar o arquivo daquele commit",
        "thread.inputFailed" => {
            "O campo de entrada não pôde receber esta discussão; tente novamente mais tarde"
        }
        "thread.list" => "Discussões",
        "thread.listAria" => "Discussões de revisão, {count} no total",
        "thread.loadFailed" => "Não foi possível ler as discussões do {forge}: {message}",
        "thread.next" => "Ir para a próxima discussão não resolvida",
        "thread.none" => "Nenhuma discussão corresponde a este filtro",
        "thread.onCommit" => "em {commit}",
        "thread.openAll" => "Ver no {forge}",
        "thread.openOnHost" => "Ver no {forge}",
        "thread.originalFailed" => "Não foi possível ler o arquivo naquele commit: {message}",
        "thread.originalLoading" => "Lendo o arquivo naquele commit…",
        "thread.originally" => "Originalmente {range}",
        "thread.outdatedSection" => {
            "{count} discussões desatualizadas: commits posteriores alteraram o código delas"
        }
        "thread.outdatedTag" => "Desatualizada",
        "thread.replies" => "{count} respostas",
        "thread.reply" => "Responder",
        "thread.replyActions" => "Opções de resposta",
        "thread.replyPlaceholder" => "Responder…",
        "thread.resolve" => "Resolver discussão",
        "thread.resolvedRow" => "Discussão resolvida · {author}",
        "thread.save" => "Salvar",
        "thread.saving" => "Salvando…",
        "thread.treeCount" => "{count} discussões não resolvidas",
        "thread.truncated" => "Há discussões demais; mostrando as primeiras {count}",
        "thread.unresolve" => "Reabrir discussão",
        "thread.unresolvedAria" => {
            "{name} tem {count} discussões não resolvidas; ir para a próxima"
        }
        "thread.unresolvedCount" => "{count} não resolvidas",
        "thread.unwrap" => "Não quebrar linhas",
        "thread.viewOriginal" => "Ver o arquivo naquele commit",
        "thread.wrap" => "Quebrar linhas",
        "thread.writeFailed" => "O {forge} não aplicou a alteração: {message}",
        "thread.writeStale" => {
            "O {noun} tem novos commits. As discussões são lidas novamente no novo head; verifique-as e tente de novo."
        }
        "thread.writeUnknown" => {
            "Não foi possível confirmar se o {forge} aplicou a alteração. As discussões estão sendo lidas novamente; verifique-as antes de tentar de novo."
        }
        "thread.writeUnsupported" => "Este serviço não permite alterar discussões aqui.",
        "time.days" => "há {n} dias",
        "time.finished" => "{state} · {time}",
        "time.hours" => "há {n} h",
        "time.minutes" => "há {n} min",
        "time.months" => "há {n} meses",
        "time.now" => "agora mesmo",
        "time.short.days" => "{n}d",
        "time.short.hours" => "{n}h",
        "time.short.minutes" => "{n}min",
        "time.short.months" => "{n} mês",
        "time.short.now" => "agora",
        "time.short.years" => "{n}s",
        "time.years" => "há {n} anos",
        "toast.actionUnknown" => {
            "Não foi possível confirmar se a ação em {name} teve efeito. Verifique no navegador antes de tentar novamente."
        }
        "toast.archiveCleanupFailed" => {
            "Arquivado; a remoção da árvore de trabalho falhou. O ramo foi mantido. Verifique a árvore de trabalho."
        }
        "toast.archiveCleanupScheduled" => "Arquivado; a árvore de trabalho será removida",
        "toast.branchUpdateFailed" => "Não foi possível atualizar o branch: {message}",
        "toast.branchUpdateStale" => "{name} tem novos commits. Revise-os antes de atualizar.",
        "toast.branchUpdated" => "Atualização do branch de {name} iniciada",
        "toast.branchesFailed" => "Não foi possível ler as branches",
        "toast.copied" => "Link copiado",
        "toast.copyFailed" => "Falha na cópia",
        "toast.expandFailed" => "Não foi possível mostrar as linhas sem alterações: {message}",
        "toast.expandStale" => {
            "O arquivo mudou após a leitura das alterações; atualize antes de expandir"
        }
        "toast.leaveFailed" => {
            "Não foi possível mudar para o diretório do projeto; tente novamente"
        }
        "toast.markReadyFailed" => "Não foi possível marcar como pronta: {message}",
        "toast.markedReady" => "{name} está pronta para revisão",
        "toast.mergeFailed" => "Não foi possível mesclar: {message}",
        "toast.mergeStale" => "{name} tem novos commits; revise-os antes de mesclar",
        "toast.merged" => "{name} foi mesclada",
        "toast.pathCopied" => "Caminho copiado",
        "toast.promptFailed" => "Não foi possível enviar a mensagem",
        "toast.prompted" => "Enviado: {text}",
        "toast.refreshFailed" => "Falha ao atualizar",
        "toast.removeFailed" => "Não foi possível remover",
        "toast.removed" => "{name} foi removido desta sessão",
        "toast.rerunFailed" => "Não foi possível reexecutar as verificações: {message}",
        "toast.rerunRequested" => "Reexecução das verificações de {name} solicitada",
        "toast.rerunStale" => {
            "{name} tem novos commits. Veja as verificações do novo commit antes de reexecutar."
        }
        "toast.restoreFailed" => "Não foi possível restaurar a árvore de trabalho: {message}",
        "toast.restored" => "Árvore de trabalho restaurada",
        "toast.reviewRequestFailed" => "Não foi possível pedir a revisão: {message}",
        "toast.reviewRequested" => "Revisão de {name} pedida a {login}",
        "toast.undo" => "Desfazer",
        "toast.undoFailed" => "Não foi possível desfazer",
        "toast.worktreeFailed" => "Não foi possível alterar a opção da árvore de trabalho",
        "toast.worktreeStarted" => {
            "Esta sessão já começou e não pode mais usar uma árvore de trabalho"
        }
        "viewed.aria" => "Marcar {name} como revisado",
        "viewed.changed" => "Alterado após a revisão",
        "viewed.count" => "{viewed}/{total}",
        "viewed.directory" => "Todos os arquivos nela foram revisados",
        "viewed.hint" => "Pressione V para alternar o arquivo atual",
        "viewed.hintHost" => "Salvo no {forge} · Pressione V para alternar o arquivo atual",
        "viewed.label" => "Revisado",
        "viewed.progress" => "{viewed} / {total} revisados",
        "viewed.progressAria" => "Arquivos revisados",
        "viewed.readFailed" => {
            "Não foi possível ler do {forge} quais arquivos foram revisados, então não é possível marcá-los: {message}"
        }
        "viewed.saveFailed" => "Não foi possível salvar o estado de revisão",
        "viewed.saving" => "Salvando no {forge}…",
        "viewed.syncFailed" => "Não foi possível salvar a marca de revisão no {forge}: {message}",
        "viewed.syncStale" => {
            "O {noun} tem novos commits, então a marca de revisão não foi salva. Atualize e marque o arquivo novamente."
        }
        "viewed.syncUnknown" => {
            "Não foi possível confirmar se a marca de revisão foi salva: {message}. Atualize para ver o estado real."
        }
        "viewed.unavailable" => "Não foi possível ler do {forge} quais arquivos foram revisados",
        "worktree.base" => "A partir de {branch}",
        "worktree.baseHead" => "A partir do HEAD atual",
        "worktree.blocked.outside-writable-root" => {
            "Os dados Git estão fora dos diretórios graváveis, como quando o espaço já é uma árvore de trabalho; ainda não é possível usar outra árvore"
        }
        "worktree.blocked.read-only" => {
            "Uma sessão somente leitura não pode usar uma árvore de trabalho"
        }
        "worktree.currentBranch" => "Atual",
        "worktree.currentBranchTip" => "Branch atual: {branch}",
        "worktree.detachedTip" => "Fora de uma branch · {commit}",
        "worktree.hint" => {
            "Execute esta sessão em sua própria árvore de trabalho: o envio cria uma branch a partir da escolhida, sem que alterações e commits afetem o diretório do projeto"
        }
        "worktree.label" => "Nova árvore de trabalho",
        "worktree.name.add" => "Dar nome ao branch novo…",
        "worktree.name.auto" => "Gerado",
        "worktree.name.label" => "Nome do branch novo",
        "worktree.namedTip" => "Branch novo {name} a partir de {branch}",
        "worktree.namedTipHead" => "Branch novo {name} a partir do HEAD atual",
        "worktree.pinned" => "Branch atual e branches padrão remotos",
        "worktree.remoteDefault" => "Padrão remoto",
        "worktree.remoteGroup" => "Remoto · {remote}",
        _ => return None,
    })
}

/// Look up forge panel copy for a locale; falls back to English, then Chinese
/// (the key-defining dictionary), matching the client locale fallback chain.
pub fn copy(locale: Locale, key: &str) -> Option<&'static str> {
    let primary = match locale {
        Locale::Zh => zh(key),
        Locale::En => en(key),
        Locale::Ja => ja(key),
        Locale::Es => es(key),
        Locale::Fr => fr(key),
        Locale::De => de(key),
        Locale::Ru => ru(key),
        Locale::Pt => pt(key),
    };
    primary.or_else(|| en(key)).or_else(|| zh(key))
}

/// Substitute `{name}` placeholders in copy text, as the client `t` does.
/// Unknown placeholders stay literal, matching the TypeScript behavior of
/// leaving unfilled slots in place.
pub fn format_copy(text: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    match params.iter().find(|(key, _)| *key == name) {
                        Some((_, value)) => out.push_str(value),
                        None => {
                            out.push('{');
                            out.push_str(name);
                            out.push('}');
                        }
                    }
                    rest = &after[close + 1..];
                } else {
                    out.push('{');
                    rest = after;
                }
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Look up and interpolate in one step.
pub fn t(locale: Locale, key: &str, params: &[(&str, &str)]) -> String {
    match copy(locale, key) {
        Some(text) => format_copy(text, params),
        None => key.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_and_fallback() {
        assert_eq!(
            copy(Locale::En, "reviewPage.chat.new"),
            Some("New conversation")
        );
        assert_eq!(copy(Locale::Zh, "retry"), Some(zh("retry").unwrap()));
        assert_eq!(copy(Locale::En, "nonexistent.key"), None);
    }

    #[test]
    fn interpolation() {
        let text = copy(Locale::En, "reviewPage.chatQuotes").unwrap();
        let filled = format_copy(text, &[("count", "3")]);
        assert!(!filled.contains("{count}"));
        assert!(filled.contains('3'));
        assert_eq!(format_copy("a {missing} b", &[]), "a {missing} b");
    }
}
