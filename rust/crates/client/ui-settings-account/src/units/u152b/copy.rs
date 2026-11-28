// Account and onboarding dictionaries from the TypeScript client.

pub(super) fn lookup(locale: &str, key: &str) -> Option<&'static str> {
    match (locale, key) {
        ("en", "accountInfo") => Some("More account information"),
        ("en", "addApiKey") => Some("Add API Key"),
        ("en", "backToHarness") => Some("Back to DeepSeek Harness"),
        ("en", "balance") => Some("Topped-up balance"),
        ("en", "balanceSignedOut") => Some("Sign in to view"),
        ("en", "balanceUnavailable") => Some("View on Platform"),
        ("en", "bonusBalance") => Some("Granted balance"),
        ("en", "browserDescription") => {
            Some(", then open it in your browser to finish signing in.")
        }
        ("en", "browserPrompt") => Some("Page did not open automatically? "),
        ("en", "browserTitle") => Some("Waiting for sign in"),
        ("en", "cancel") => Some("Cancel"),
        ("en", "close") => Some("Close"),
        ("en", "completing") => Some("Completing sign in…"),
        ("en", "contactUs") => Some("Feedback"),
        ("en", "copiedLink") => Some("Link copied"),
        ("en", "copyFailed") => Some("Copy failed"),
        ("en", "copyLink") => Some("Copy sign-in link"),
        ("en", "expired") => Some("Sign in expired. Try again."),
        ("en", "failed") => Some("Could not complete the operation. Try again."),
        ("en", "failureTitle") => Some("Could not sign in"),
        ("en", "initializing") => Some("Starting sign in…"),
        ("en", "loading") => Some("Loading…"),
        ("en", "loginDescription") => Some(
            "Sign in to your DeepSeek account or add an API Key to get started. Your projects and files are stored locally.",
        ),
        ("en", "loginTitle") => Some("Get started"),
        ("en", "menu") => Some("Account menu"),
        ("en", "modelSignInRequired") => Some("Model unavailable. Please sign in and try again."),
        ("en", "more") => Some("More"),
        ("en", "nav") => Some("Account"),
        ("en", "noResponse") => {
            Some("Something went wrong. Please check your network connection and try again.")
        }
        ("en", "onboardingArtworkLocale") => Some("en"),
        ("en", "onboardingBack") => Some("Back"),
        ("en", "onboardingBrand") => Some("DeepSeek Harness"),
        ("en", "onboardingCompact") => Some("Results only"),
        ("en", "onboardingCompactDescription") => {
            Some("See just the results in a clean, simple interface")
        }
        ("en", "onboardingContinue") => Some("Continue"),
        ("en", "onboardingCredit") => Some("Add credits"),
        ("en", "onboardingCreditDescription") => Some(
            "DeepSeek Harness charges credits based on the tokens used by models and tools. Add credits in advance to keep your tasks running without interruption. Your balance is only used while the agent is working on a task.",
        ),
        ("en", "onboardingDetailed") => Some("Full details"),
        ("en", "onboardingDetailedDescription") => {
            Some("See the full process for easier debugging and troubleshooting")
        }
        ("en", "onboardingDevelopment") => Some("Coding & development"),
        ("en", "onboardingDevelopmentDescription") => {
            Some("Edit code, debug issues, run commands, manage project files, and more")
        }
        ("en", "onboardingEnter") => Some("Open app"),
        ("en", "onboardingFundedTopUp") => Some("Add credits"),
        ("en", "onboardingGoTopUp") => Some("Add credits"),
        ("en", "onboardingIntroduction") => Some(
            "DeepSeek Harness works in a local folder and uses tools to read and write files on your computer. It can help you research and organize information, create documents and spreadsheets, write code, troubleshoot issues, and more.",
        ),
        ("en", "onboardingKeepSetting") => Some("Continue setup"),
        ("en", "onboardingLater") => Some("Next"),
        ("en", "onboardingLoading") => Some("Loading settings…"),
        ("en", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness can’t start new tasks without credits. You can add them later in Settings → Account.",
        ),
        ("en", "onboardingNoCreditTitle") => Some("Skip adding credits?"),
        ("en", "onboardingOffice") => Some("Office & creative work"),
        ("en", "onboardingOfficeDescription") => {
            Some("Edit documents, organize data, create presentations, and more")
        }
        ("en", "onboardingProcess") => Some("How much detail would you like to see?"),
        ("en", "onboardingProcessDescription") => {
            Some("This only changes how progress is shown, not what DeepSeek Harness can do.")
        }
        ("en", "onboardingPurposeDescription") => {
            Some("We’ll tailor the interface and tools to fit the way you work.")
        }
        ("en", "onboardingPurposePrefix") => Some("What would you like"),
        ("en", "onboardingPurposeSuffix") => Some("to help with?"),
        ("en", "onboardingRetry") => Some("Retry"),
        ("en", "onboardingSaveFailed") => Some("Could not save settings. Try again."),
        ("en", "onboardingSkip") => Some("Skip"),
        ("en", "onboardingSkipDescription") => Some(
            "You can change how progress, performance, and usage are displayed, or enable Coding Tools, anytime in Settings → General.",
        ),
        ("en", "onboardingSkipTitle") => Some("Skip setup?"),
        ("en", "onboardingStandard") => Some("Key details"),
        ("en", "onboardingStandardDescription") => {
            Some("Focus on results, with only the most important steps and actions shown")
        }
        ("en", "onboardingStart") => Some("Get started"),
        ("en", "onboardingTopUp") => Some("Add credits"),
        ("en", "onboardingUnderstood") => Some("Got it"),
        ("en", "onboardingWelcome") => Some("Welcome to"),
        ("en", "open") => Some("Open browser"),
        ("en", "platformFailed") => Some("Could not complete the operation. Try again."),
        ("en", "platformRetry") => Some("Retry"),
        ("en", "profileUnavailable") => Some("Account details are not available yet."),
        ("en", "quotaDescription") => Some(
            "DeepSeek Harness cannot start a new task with this account when no balance is available. Would you like to top up? You can also top up later in Settings → Account.",
        ),
        ("en", "quotaTitle") => Some("No balance available"),
        ("en", "quotaTopUp") => Some("Top up"),
        ("en", "retry") => Some("Sign in again"),
        ("en", "sessionExpired") => {
            Some("You have signed out of your account, please log in again.")
        }
        ("en", "settings") => Some("Settings"),
        ("en", "settingsSignedOutDescription") => {
            Some("Sign in to DeepSeek Harness to get your dedicated API Key")
        }
        ("en", "settingsSignedOutTitle") => Some("You are not signed in to DeepSeek Harness"),
        ("en", "signIn") => Some("Sign in"),
        ("en", "signInDescription") => Some("Use your DeepSeek account to get started."),
        ("en", "signOut") => Some("Sign out"),
        ("en", "signOutDescription") => {
            Some("Signing out will not delete any data. You can sign in to this account again.")
        }
        ("en", "signOutRunningDescription") => {
            Some("Tasks are currently running. Signing out will interrupt them. Sign out now?")
        }
        ("en", "signOutUnknownDescription") => Some(
            "Could not check running tasks. Signing out may interrupt tasks using this account. Sign out now?",
        ),
        ("en", "signedIn") => Some("Signed in to DeepSeek"),
        ("en", "signedOut") => Some("Not signed in"),
        ("en", "timeoutDescription") => Some("Sign in again to continue."),
        ("en", "timeoutTitle") => Some("Sign in timed out"),
        ("en", "topUp") => Some("Top up"),
        ("en", "usage") => Some("View usage"),
        ("en", "waiting") => Some("Continue in your browser"),
        ("zh", "accountInfo") => Some("更多账号信息"),
        ("zh", "addApiKey") => Some("添加 API Key"),
        ("zh", "backToHarness") => Some("返回 DeepSeek Harness"),
        ("zh", "balance") => Some("充值余额"),
        ("zh", "balanceSignedOut") => Some("登录后查看"),
        ("zh", "balanceUnavailable") => Some("前往开放平台查看"),
        ("zh", "bonusBalance") => Some("赠金余额"),
        ("zh", "browserDescription") => Some("，手动打开登录页完成登录。"),
        ("zh", "browserPrompt") => Some("没有自动打开新页面？"),
        ("zh", "browserTitle") => Some("等待登录"),
        ("zh", "cancel") => Some("取消"),
        ("zh", "close") => Some("关闭"),
        ("zh", "completing") => Some("正在完成登录…"),
        ("zh", "contactUs") => Some("意见反馈"),
        ("zh", "copiedLink") => Some("链接已复制"),
        ("zh", "copyFailed") => Some("复制失败"),
        ("zh", "copyLink") => Some("复制登录链接"),
        ("zh", "expired") => Some("登录已过期，请重试。"),
        ("zh", "failed") => Some("操作未完成，请重试。"),
        ("zh", "failureTitle") => Some("登录失败"),
        ("zh", "initializing") => Some("正在发起登录…"),
        ("zh", "loading") => Some("加载中…"),
        ("zh", "loginDescription") => {
            Some("登录 DeepSeek 账号，或添加 API Key，即可开始使用。你的项目和文件保存在本地。")
        }
        ("zh", "loginTitle") => Some("开始使用"),
        ("zh", "menu") => Some("账号菜单"),
        ("zh", "modelSignInRequired") => Some("当前模型暂不可用，请登录后再试"),
        ("zh", "more") => Some("更多"),
        ("zh", "nav") => Some("账号与余额"),
        ("zh", "noResponse") => Some("操作未完成，可能是网络异常，请检查你的网络状况后重试"),
        ("zh", "onboardingArtworkLocale") => Some("zh"),
        ("zh", "onboardingBack") => Some("上一步"),
        ("zh", "onboardingBrand") => Some("DeepSeek Harness"),
        ("zh", "onboardingCompact") => Some("聚焦结果"),
        ("zh", "onboardingCompactDescription") => Some("只看结果，保持界面简洁明了"),
        ("zh", "onboardingContinue") => Some("继续"),
        ("zh", "onboardingCredit") => Some("准备可用额度"),
        ("zh", "onboardingCreditDescription") => Some(
            "DeepSeek Harness 执行任务时，会根据模型与工具使用的 token 量扣除额度。请提前添加额度，避免任务在执行过程中被迫中断。你的余额只会在 Agent 实际执行任务时消耗。",
        ),
        ("zh", "onboardingDetailed") => Some("完整过程"),
        ("zh", "onboardingDetailedDescription") => Some("查看完整工作过程，方便调试和排查问题"),
        ("zh", "onboardingDevelopment") => Some("代码与开发"),
        ("zh", "onboardingDevelopmentDescription") => {
            Some("修改代码、调试问题、运行命令和管理项目文件等")
        }
        ("zh", "onboardingEnter") => Some("进入应用"),
        ("zh", "onboardingFundedTopUp") => Some("去充值"),
        ("zh", "onboardingGoTopUp") => Some("前往充值"),
        ("zh", "onboardingIntroduction") => Some(
            "DeepSeek Harness 会以本地文件夹作为工作区，通过调用各种工具，读写本机文件，完成搜索整理资料、制作文档表格、编写代码、排查问题等各种任务。",
        ),
        ("zh", "onboardingKeepSetting") => Some("继续设置"),
        ("zh", "onboardingLater") => Some("下一步"),
        ("zh", "onboardingLoading") => Some("正在加载设置…"),
        ("zh", "onboardingNoCreditDescription") => Some(
            "没有可用额度时，DeepSeek Harness 将无法开始新的任务。你可以稍后前往 设置 → 账号与余额 进行充值。",
        ),
        ("zh", "onboardingNoCreditTitle") => Some("暂时跳过充值？"),
        ("zh", "onboardingOffice") => Some("办公与创作"),
        ("zh", "onboardingOfficeDescription") => Some("编辑文档、整理数据和制作演示文稿等"),
        ("zh", "onboardingProcess") => Some("你希望看到多少工作过程？"),
        ("zh", "onboardingProcessDescription") => {
            Some("这只会影响工作过程的展示方式，不会影响 DeepSeek Harness 的工作能力。")
        }
        ("zh", "onboardingPurposeDescription") => {
            Some("我们会根据你的选择调整界面和工具，以更适合你的工作方式。")
        }
        ("zh", "onboardingPurposePrefix") => Some("你希望"),
        ("zh", "onboardingPurposeSuffix") => Some("帮你做什么？"),
        ("zh", "onboardingRetry") => Some("重试"),
        ("zh", "onboardingSaveFailed") => Some("未能保存设置，请重试。"),
        ("zh", "onboardingSkip") => Some("跳过"),
        ("zh", "onboardingSkipDescription") => Some(
            "你可以随时前往 设置 → 通用设置 中调整工作过程、性能与用量展示方式或开启代码工作工具。",
        ),
        ("zh", "onboardingSkipTitle") => Some("跳过设置？"),
        ("zh", "onboardingStandard") => Some("关键细节"),
        ("zh", "onboardingStandardDescription") => Some("结果优先，仅展示重要步骤和关键操作"),
        ("zh", "onboardingStart") => Some("开始设置"),
        ("zh", "onboardingTopUp") => Some("去充值"),
        ("zh", "onboardingUnderstood") => Some("我知道了"),
        ("zh", "onboardingWelcome") => Some("欢迎使用"),
        ("zh", "open") => Some("打开浏览器"),
        ("zh", "platformFailed") => Some("操作未完成，请重试"),
        ("zh", "platformRetry") => Some("重试"),
        ("zh", "profileUnavailable") => Some("账号资料暂不可用"),
        ("zh", "quotaDescription") => Some(
            "没有可用额度时，DeepSeek Harness 无法开始新的任务，是否前往充值？或者可以稍后前往 设置 → 账号与余额 进行充值。",
        ),
        ("zh", "quotaTitle") => Some("当前无可用余额"),
        ("zh", "quotaTopUp") => Some("去充值"),
        ("zh", "retry") => Some("重新登录"),
        ("zh", "sessionExpired") => Some("登录信息已失效，请重新登录"),
        ("zh", "settings") => Some("设置"),
        ("zh", "settingsSignedOutDescription") => {
            Some("登录 DeepSeek Harness 账号获取专属 API Key")
        }
        ("zh", "settingsSignedOutTitle") => Some("当前未登录 DeepSeek Harness 账号"),
        ("zh", "signIn") => Some("登录"),
        ("zh", "signInDescription") => Some("登录 DeepSeek 账号以开始使用"),
        ("zh", "signOut") => Some("退出登录"),
        ("zh", "signOutDescription") => Some("退出登录不会丢失任何数据，你仍可以登录此账号。"),
        ("zh", "signOutRunningDescription") => {
            Some("当前有进程正在执行中，点击“退出登录”，将会打断进程，是否即刻退出登录？")
        }
        ("zh", "signOutUnknownDescription") => {
            Some("暂时无法确认任务状态。退出登录可能会中断使用此账号的任务，是否继续？")
        }
        ("zh", "signedIn") => Some("已登录 DeepSeek"),
        ("zh", "signedOut") => Some("尚未登录"),
        ("zh", "timeoutDescription") => Some("请重新登录后继续操作。"),
        ("zh", "timeoutTitle") => Some("登录已超时"),
        ("zh", "topUp") => Some("充值"),
        ("zh", "usage") => Some("查询用量"),
        ("zh", "waiting") => Some("请在浏览器中继续"),
        ("ja", "accountInfo") => Some("アカウント情報の詳細"),
        ("ja", "addApiKey") => Some("API Key を追加"),
        ("ja", "backToHarness") => Some("DeepSeek Harness に戻る"),
        ("ja", "balance") => Some("チャージ残高"),
        ("ja", "balanceSignedOut") => Some("ログインして表示"),
        ("ja", "balanceUnavailable") => Some("Platform で表示"),
        ("ja", "bonusBalance") => Some("付与残高"),
        ("ja", "browserDescription") => {
            Some("をコピーし、ブラウザで開いてログインを完了してください。")
        }
        ("ja", "browserPrompt") => Some("ページが自動で開きませんでしたか？ "),
        ("ja", "browserTitle") => Some("ログインを待機中"),
        ("ja", "cancel") => Some("キャンセル"),
        ("ja", "close") => Some("閉じる"),
        ("ja", "completing") => Some("ログインを完了しています…"),
        ("ja", "contactUs") => Some("フィードバック"),
        ("ja", "copiedLink") => Some("リンクをコピーしました"),
        ("ja", "copyFailed") => Some("コピーに失敗しました"),
        ("ja", "copyLink") => Some("ログインリンクをコピー"),
        ("ja", "expired") => Some("ログインの有効期限が切れました。もう一度お試しください。"),
        ("ja", "failed") => Some("操作を完了できませんでした。もう一度お試しください。"),
        ("ja", "failureTitle") => Some("ログインできませんでした"),
        ("ja", "initializing") => Some("ログインを開始しています…"),
        ("ja", "loading") => Some("読み込み中…"),
        ("ja", "loginDescription") => Some(
            "DeepSeek アカウントにログインするか、API Key を追加して開始します。プロジェクトとファイルはローカルに保存されます。",
        ),
        ("ja", "loginTitle") => Some("はじめに"),
        ("ja", "menu") => Some("アカウントメニュー"),
        ("ja", "modelSignInRequired") => {
            Some("モデルを利用できません。ログインしてから再試行してください。")
        }
        ("ja", "more") => Some("その他"),
        ("ja", "nav") => Some("アカウント"),
        ("ja", "noResponse") => {
            Some("問題が発生しました。ネットワーク接続を確認して、もう一度お試しください。")
        }
        ("ja", "onboardingArtworkLocale") => Some("en"),
        ("ja", "onboardingBack") => Some("戻る"),
        ("ja", "onboardingBrand") => Some("DeepSeek Harness"),
        ("ja", "onboardingCompact") => Some("結果のみ"),
        ("ja", "onboardingCompactDescription") => {
            Some("シンプルでクリーンなインターフェースで結果だけを表示します")
        }
        ("ja", "onboardingContinue") => Some("続ける"),
        ("ja", "onboardingCredit") => Some("クレジットを追加"),
        ("ja", "onboardingCreditDescription") => Some(
            "DeepSeek Harness は、モデルとツールが使用したトークンに基づいてクレジットを消費します。タスクを中断なく実行し続けるために、事前にクレジットを追加してください。残高はエージェントがタスクを実行している間のみ使用されます。",
        ),
        ("ja", "onboardingDetailed") => Some("すべての詳細"),
        ("ja", "onboardingDetailedDescription") => {
            Some("デバッグやトラブルシューティングをしやすいよう、すべてのプロセスを表示します")
        }
        ("ja", "onboardingDevelopment") => Some("コーディング・開発"),
        ("ja", "onboardingDevelopmentDescription") => {
            Some("コードの編集、デバッグ、コマンドの実行、プロジェクトファイルの管理など")
        }
        ("ja", "onboardingEnter") => Some("アプリを開く"),
        ("ja", "onboardingFundedTopUp") => Some("クレジットを追加"),
        ("ja", "onboardingGoTopUp") => Some("クレジットを追加"),
        ("ja", "onboardingIntroduction") => Some(
            "DeepSeek Harness はローカルフォルダで動作し、ツールを使ってお使いのコンピューター上のファイルを読み書きします。情報の調査や整理、ドキュメントやスプレッドシートの作成、コードの作成、問題のトラブルシューティングなどに役立ちます。",
        ),
        ("ja", "onboardingKeepSetting") => Some("セットアップを続ける"),
        ("ja", "onboardingLater") => Some("次へ"),
        ("ja", "onboardingLoading") => Some("設定を読み込んでいます…"),
        ("ja", "onboardingNoCreditDescription") => Some(
            "クレジットがないと DeepSeek Harness は新しいタスクを開始できません。後から設定 → アカウントで追加できます。",
        ),
        ("ja", "onboardingNoCreditTitle") => Some("クレジットの追加をスキップしますか？"),
        ("ja", "onboardingOffice") => Some("オフィス・クリエイティブ作業"),
        ("ja", "onboardingOfficeDescription") => {
            Some("ドキュメントの編集、データの整理、プレゼンテーションの作成など")
        }
        ("ja", "onboardingProcess") => Some("どの程度の詳細を表示しますか？"),
        ("ja", "onboardingProcessDescription") => {
            Some("これは進捗の表示方法を変えるだけで、DeepSeek Harness の機能には影響しません。")
        }
        ("ja", "onboardingPurposeDescription") => {
            Some("お仕事のスタイルに合わせてインターフェースとツールを調整します。")
        }
        ("ja", "onboardingPurposePrefix") => Some(""),
        ("ja", "onboardingPurposeSuffix") => Some("にどのような作業を任せたいですか？"),
        ("ja", "onboardingRetry") => Some("再試行"),
        ("ja", "onboardingSaveFailed") => {
            Some("設定を保存できませんでした。もう一度お試しください。")
        }
        ("ja", "onboardingSkip") => Some("スキップ"),
        ("ja", "onboardingSkipDescription") => Some(
            "進捗、パフォーマンス、利用状況の表示方法や Coding Tools の有効化は、設定 → 一般でいつでも変更できます。",
        ),
        ("ja", "onboardingSkipTitle") => Some("セットアップをスキップしますか？"),
        ("ja", "onboardingStandard") => Some("重要な詳細"),
        ("ja", "onboardingStandardDescription") => {
            Some("結果を中心に、重要なステップとアクションのみを表示します")
        }
        ("ja", "onboardingStart") => Some("始める"),
        ("ja", "onboardingTopUp") => Some("クレジットを追加"),
        ("ja", "onboardingUnderstood") => Some("了解"),
        ("ja", "onboardingWelcome") => Some("ようこそ"),
        ("ja", "open") => Some("ブラウザで開く"),
        ("ja", "platformFailed") => Some("操作を完了できませんでした。再試行してください。"),
        ("ja", "platformRetry") => Some("再試行"),
        ("ja", "profileUnavailable") => Some("アカウント情報はまだ利用できません。"),
        ("ja", "quotaDescription") => Some(
            "残高がない場合、DeepSeek Harness はこのアカウントで新しいタスクを開始できません。チャージしますか？後から設定 → アカウントでチャージすることもできます。",
        ),
        ("ja", "quotaTitle") => Some("残高がありません"),
        ("ja", "quotaTopUp") => Some("チャージ"),
        ("ja", "retry") => Some("再ログイン"),
        ("ja", "sessionExpired") => {
            Some("アカウントからログアウトしました。もう一度ログインしてください。")
        }
        ("ja", "settings") => Some("設定"),
        ("ja", "settingsSignedOutDescription") => {
            Some("DeepSeek Harness にログインして専用の API Key を取得してください")
        }
        ("ja", "settingsSignedOutTitle") => Some("DeepSeek Harness にログインしていません"),
        ("ja", "signIn") => Some("ログイン"),
        ("ja", "signInDescription") => Some("DeepSeek アカウントで始めましょう。"),
        ("ja", "signOut") => Some("ログアウト"),
        ("ja", "signOutDescription") => {
            Some("ログアウトしてもデータは削除されません。このアカウントに再度ログインできます。")
        }
        ("ja", "signOutRunningDescription") => Some(
            "現在実行中のタスクがあります。ログアウトすると中断されます。今すぐログアウトしますか？",
        ),
        ("ja", "signOutUnknownDescription") => Some(
            "実行中のタスクを確認できませんでした。ログアウトすると、このアカウントを使用しているタスクが中断される可能性があります。今すぐログアウトしますか？",
        ),
        ("ja", "signedIn") => Some("DeepSeek にログイン済み"),
        ("ja", "signedOut") => Some("未ログイン"),
        ("ja", "timeoutDescription") => Some("続行するには再ログインしてください。"),
        ("ja", "timeoutTitle") => Some("ログインがタイムアウトしました"),
        ("ja", "topUp") => Some("チャージ"),
        ("ja", "usage") => Some("利用状況を表示"),
        ("ja", "waiting") => Some("ブラウザで続行してください"),
        ("es", "accountInfo") => Some("Más información de la cuenta"),
        ("es", "addApiKey") => Some("Agregar clave API"),
        ("es", "backToHarness") => Some("Volver a DeepSeek Harness"),
        ("es", "balance") => Some("Saldo recargado"),
        ("es", "balanceSignedOut") => Some("Inicia sesión para ver"),
        ("es", "balanceUnavailable") => Some("Ver en plataforma"),
        ("es", "bonusBalance") => Some("Saldo concedido"),
        ("es", "browserDescription") => {
            Some(", luego ábrelo en tu navegador para terminar de iniciar sesión.")
        }
        ("es", "browserPrompt") => Some("¿La página no se abrió automáticamente? "),
        ("es", "browserTitle") => Some("Esperando iniciar sesión"),
        ("es", "cancel") => Some("Cancelar"),
        ("es", "close") => Some("Cerrar"),
        ("es", "completing") => Some("Completando el inicio de sesión…"),
        ("es", "contactUs") => Some("Comentarios"),
        ("es", "copiedLink") => Some("Enlace copiado"),
        ("es", "copyFailed") => Some("Copia fallida"),
        ("es", "copyLink") => Some("Copiar enlace de inicio de sesión"),
        ("es", "expired") => Some("Iniciar sesión caducado. Intentar otra vez."),
        ("es", "failed") => Some("No se pudo completar la operación. Intentar otra vez."),
        ("es", "failureTitle") => Some("No se pudo iniciar sesión"),
        ("es", "initializing") => Some("Iniciando sesión..."),
        ("es", "loading") => Some("Cargando…"),
        ("es", "loginDescription") => Some(
            "Inicie sesión en su cuenta DeepSeek o agregue una clave API para comenzar. Sus proyectos y archivos se almacenan localmente.",
        ),
        ("es", "loginTitle") => Some("empezar"),
        ("es", "menu") => Some("Menú de cuenta"),
        ("es", "modelSignInRequired") => {
            Some("Modelo no disponible. Por favor inicia sesión y vuelve a intentarlo.")
        }
        ("es", "more") => Some("Más"),
        ("es", "nav") => Some("Cuenta"),
        ("es", "noResponse") => {
            Some("Algo salió mal. Verifique su conexión de red e inténtelo nuevamente.")
        }
        ("es", "onboardingArtworkLocale") => Some("en"),
        ("es", "onboardingBack") => Some("Atrás"),
        ("es", "onboardingBrand") => Some("DeepSeek Harness"),
        ("es", "onboardingCompact") => Some("Sólo resultados"),
        ("es", "onboardingCompactDescription") => {
            Some("Vea solo los resultados en una interfaz limpia y sencilla")
        }
        ("es", "onboardingContinue") => Some("Continuar"),
        ("es", "onboardingCredit") => Some("Añadir créditos"),
        ("es", "onboardingCreditDescription") => Some(
            "DeepSeek Harness cobra créditos en función de los tokens utilizados por los modelos y herramientas. Agregue créditos por adelantado para mantener sus tareas ejecutándose sin interrupciones. Su saldo solo se utiliza mientras el agente está trabajando en una tarea.",
        ),
        ("es", "onboardingDetailed") => Some("Detalles completos"),
        ("es", "onboardingDetailedDescription") => Some(
            "Vea el proceso completo para facilitar la depuración y la resolución de problemas",
        ),
        ("es", "onboardingDevelopment") => Some("Codificación y desarrollo"),
        ("es", "onboardingDevelopmentDescription") => Some(
            "Edite código, depure problemas, ejecute comandos, administre archivos de proyectos y más",
        ),
        ("es", "onboardingEnter") => Some("Abrir aplicación"),
        ("es", "onboardingFundedTopUp") => Some("Añadir créditos"),
        ("es", "onboardingGoTopUp") => Some("Añadir créditos"),
        ("es", "onboardingIntroduction") => Some(
            "DeepSeek Harness funciona en una carpeta local y utiliza herramientas para leer y escribir archivos en su computadora. Puede ayudarle a investigar y organizar información, crear documentos y hojas de cálculo, escribir código, solucionar problemas y más.",
        ),
        ("es", "onboardingKeepSetting") => Some("Continuar con la configuración"),
        ("es", "onboardingLater") => Some("Siguiente"),
        ("es", "onboardingLoading") => Some("Cargando configuración…"),
        ("es", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness no puede iniciar nuevas tareas sin créditos. Puede agregarlos más tarde en Configuración → Cuenta.",
        ),
        ("es", "onboardingNoCreditTitle") => Some("¿Omitir agregar créditos?"),
        ("es", "onboardingOffice") => Some("Oficina y trabajo creativo"),
        ("es", "onboardingOfficeDescription") => {
            Some("Edite documentos, organice datos, cree presentaciones y más")
        }
        ("es", "onboardingProcess") => Some("¿Cuántos detalles te gustaría ver?"),
        ("es", "onboardingProcessDescription") => Some(
            "Esto solo cambia cómo se muestra el progreso, no lo que puede hacer DeepSeek Harness.",
        ),
        ("es", "onboardingPurposeDescription") => Some(
            "Adaptaremos la interfaz y las herramientas para que se adapten a su forma de trabajar.",
        ),
        ("es", "onboardingPurposePrefix") => Some("¿En qué quieres que "),
        ("es", "onboardingPurposeSuffix") => Some(" te ayude?"),
        ("es", "onboardingRetry") => Some("Reintentar"),
        ("es", "onboardingSaveFailed") => {
            Some("No se pudo guardar la configuración. Intentar otra vez.")
        }
        ("es", "onboardingSkip") => Some("Saltar"),
        ("es", "onboardingSkipDescription") => Some(
            "Puede cambiar cómo se muestran el progreso, el rendimiento y el uso, o habilitar las herramientas de codificación, en cualquier momento en Configuración → General.",
        ),
        ("es", "onboardingSkipTitle") => Some("¿Saltar configuración?"),
        ("es", "onboardingStandard") => Some("Detalles clave"),
        ("es", "onboardingStandardDescription") => Some(
            "Centrarse en los resultados, mostrando solo los pasos y acciones más importantes.",
        ),
        ("es", "onboardingStart") => Some("empezar"),
        ("es", "onboardingTopUp") => Some("Añadir créditos"),
        ("es", "onboardingUnderstood") => Some("Lo tengo"),
        ("es", "onboardingWelcome") => Some("Bienvenido a"),
        ("es", "open") => Some("Abrir navegador"),
        ("es", "platformFailed") => Some("No se pudo completar la operación. Intentar otra vez."),
        ("es", "platformRetry") => Some("Reintentar"),
        ("es", "profileUnavailable") => Some("Los detalles de la cuenta aún no están disponibles."),
        ("es", "quotaDescription") => Some(
            "DeepSeek Harness no puede iniciar una nueva tarea con esta cuenta cuando no hay saldo disponible. ¿Quieres recargar? También puedes recargar más tarde en Configuración → Cuenta.",
        ),
        ("es", "quotaTitle") => Some("No hay saldo disponible"),
        ("es", "quotaTopUp") => Some("Recargar"),
        ("es", "retry") => Some("Iniciar sesión nuevamente"),
        ("es", "sessionExpired") => {
            Some("Has cerrado sesión en tu cuenta, inicia sesión nuevamente.")
        }
        ("es", "settings") => Some("Configuración"),
        ("es", "settingsSignedOutDescription") => {
            Some("Inicie sesión en DeepSeek Harness para obtener su clave API dedicada")
        }
        ("es", "settingsSignedOutTitle") => Some("No has iniciado sesión en DeepSeek Harness"),
        ("es", "signIn") => Some("Iniciar sesión"),
        ("es", "signInDescription") => Some("Utilice su cuenta DeepSeek para comenzar."),
        ("es", "signOut") => Some("Cerrar sesión"),
        ("es", "signOutDescription") => Some(
            "Cerrar sesión no eliminará ningún dato. Puede iniciar sesión en esta cuenta nuevamente.",
        ),
        ("es", "signOutRunningDescription") => Some(
            "Las tareas se están ejecutando actualmente. Cerrar sesión los interrumpirá. ¿Cerrar sesión ahora?",
        ),
        ("es", "signOutUnknownDescription") => Some(
            "No se pudieron verificar las tareas en ejecución. Cerrar sesión puede interrumpir las tareas que utilizan esta cuenta. ¿Cerrar sesión ahora?",
        ),
        ("es", "signedIn") => Some("Iniciado sesión en DeepSeek"),
        ("es", "signedOut") => Some("No iniciado sesión"),
        ("es", "timeoutDescription") => Some("Inicia sesión nuevamente para continuar."),
        ("es", "timeoutTitle") => Some("Se agotó el tiempo de inicio de sesión"),
        ("es", "topUp") => Some("Recargar"),
        ("es", "usage") => Some("Ver uso"),
        ("es", "waiting") => Some("Continuar en tu navegador"),
        ("fr", "accountInfo") => Some("Plus d'informations sur le compte"),
        ("fr", "addApiKey") => Some("Ajouter une clé API"),
        ("fr", "backToHarness") => Some("Retour à DeepSeek Harness"),
        ("fr", "balance") => Some("Solde rechargé"),
        ("fr", "balanceSignedOut") => Some("Connectez-vous pour voir"),
        ("fr", "balanceUnavailable") => Some("Afficher sur la plateforme"),
        ("fr", "bonusBalance") => Some("Solde accordé"),
        ("fr", "browserDescription") => {
            Some(", puis ouvrez-le dans votre navigateur pour terminer la connexion.")
        }
        ("fr", "browserPrompt") => Some("La page ne s'est pas ouverte automatiquement ? "),
        ("fr", "browserTitle") => Some("En attente de connexion"),
        ("fr", "cancel") => Some("Annuler"),
        ("fr", "close") => Some("Fermer"),
        ("fr", "completing") => Some("Connexion terminée…"),
        ("fr", "contactUs") => Some("Commentaires"),
        ("fr", "copiedLink") => Some("Lien copié"),
        ("fr", "copyFailed") => Some("Échec de la copie"),
        ("fr", "copyLink") => Some("Copier le lien de connexion"),
        ("fr", "expired") => Some("Connexion expirée. Essayer à nouveau."),
        ("fr", "failed") => Some("Impossible de terminer l'opération. Essayer à nouveau."),
        ("fr", "failureTitle") => Some("Impossible de se connecter"),
        ("fr", "initializing") => Some("Début de la connexion…"),
        ("fr", "loading") => Some("Chargement…"),
        ("fr", "loginDescription") => Some(
            "Connectez-vous à votre compte DeepSeek ou ajoutez une clé API pour commencer. Vos projets et fichiers sont stockés localement.",
        ),
        ("fr", "loginTitle") => Some("Commencez"),
        ("fr", "menu") => Some("Menu du compte"),
        ("fr", "modelSignInRequired") => {
            Some("Modèle indisponible. Veuillez vous connecter et réessayer.")
        }
        ("fr", "more") => Some("Plus"),
        ("fr", "nav") => Some("Compte"),
        ("fr", "noResponse") => Some(
            "Quelque chose s'est mal passé. Veuillez vérifier votre connexion réseau et réessayer.",
        ),
        ("fr", "onboardingArtworkLocale") => Some("en"),
        ("fr", "onboardingBack") => Some("Retour"),
        ("fr", "onboardingBrand") => Some("DeepSeek Harness"),
        ("fr", "onboardingCompact") => Some("Résultats uniquement"),
        ("fr", "onboardingCompactDescription") => {
            Some("Visualisez uniquement les résultats dans une interface claire et simple")
        }
        ("fr", "onboardingContinue") => Some("Continuer"),
        ("fr", "onboardingCredit") => Some("Ajouter des crédits"),
        ("fr", "onboardingCreditDescription") => Some(
            "DeepSeek Harness facture des crédits en fonction des jetons utilisés par les modèles et les outils. Ajoutez des crédits à l'avance pour que vos tâches continuent de s'exécuter sans interruption. Votre solde n'est utilisé que lorsque l'agent travaille sur une tâche.",
        ),
        ("fr", "onboardingDetailed") => Some("Tous les détails"),
        ("fr", "onboardingDetailedDescription") => {
            Some("Consultez le processus complet pour faciliter le débogage et le dépannage")
        }
        ("fr", "onboardingDevelopment") => Some("Codage et développement"),
        ("fr", "onboardingDevelopmentDescription") => Some(
            "Modifiez le code, déboguez les problèmes, exécutez des commandes, gérez les fichiers de projet, etc.",
        ),
        ("fr", "onboardingEnter") => Some("Ouvrir l'application"),
        ("fr", "onboardingFundedTopUp") => Some("Ajouter des crédits"),
        ("fr", "onboardingGoTopUp") => Some("Ajouter des crédits"),
        ("fr", "onboardingIntroduction") => Some(
            "DeepSeek Harness fonctionne dans un dossier local et utilise des outils pour lire et écrire des fichiers sur votre ordinateur. Il peut vous aider à rechercher et à organiser des informations, à créer des documents et des feuilles de calcul, à écrire du code, à résoudre des problèmes, etc.",
        ),
        ("fr", "onboardingKeepSetting") => Some("Continuer la configuration"),
        ("fr", "onboardingLater") => Some("Suivant"),
        ("fr", "onboardingLoading") => Some("Chargement des paramètres…"),
        ("fr", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness ne peut pas démarrer de nouvelles tâches sans crédits. Vous pourrez les ajouter plus tard dans Paramètres → Compte.",
        ),
        ("fr", "onboardingNoCreditTitle") => Some("Ignorer l'ajout de crédits ?"),
        ("fr", "onboardingOffice") => Some("Bureau et travail créatif"),
        ("fr", "onboardingOfficeDescription") => Some(
            "Modifiez des documents, organisez des données, créez des présentations et bien plus encore",
        ),
        ("fr", "onboardingProcess") => Some("Combien de détails aimeriez-vous voir ?"),
        ("fr", "onboardingProcessDescription") => Some(
            "Cela change uniquement la façon dont la progression est affichée, pas ce que DeepSeek Harness peut faire.",
        ),
        ("fr", "onboardingPurposeDescription") => {
            Some("Nous adapterons l’interface et les outils à votre façon de travailler.")
        }
        ("fr", "onboardingPurposePrefix") => Some("Que souhaitez-vous que "),
        ("fr", "onboardingPurposeSuffix") => Some(" fasse pour vous ?"),
        ("fr", "onboardingRetry") => Some("Réessayer"),
        ("fr", "onboardingSaveFailed") => {
            Some("Impossible d'enregistrer les paramètres. Essayer à nouveau.")
        }
        ("fr", "onboardingSkip") => Some("Sauter"),
        ("fr", "onboardingSkipDescription") => Some(
            "Vous pouvez modifier la façon dont la progression, les performances et l'utilisation sont affichées, ou activer les outils de codage, à tout moment dans Paramètres → Général.",
        ),
        ("fr", "onboardingSkipTitle") => Some("Ignorer la configuration ?"),
        ("fr", "onboardingStandard") => Some("Détails clés"),
        ("fr", "onboardingStandardDescription") => Some(
            "Concentrez-vous sur les résultats, en affichant uniquement les étapes et actions les plus importantes.",
        ),
        ("fr", "onboardingStart") => Some("Commencez"),
        ("fr", "onboardingTopUp") => Some("Ajouter des crédits"),
        ("fr", "onboardingUnderstood") => Some("Je l'ai compris"),
        ("fr", "onboardingWelcome") => Some("Bienvenue à"),
        ("fr", "open") => Some("Ouvrir le navigateur"),
        ("fr", "platformFailed") => Some("Impossible de terminer l'opération. Essayer à nouveau."),
        ("fr", "platformRetry") => Some("Réessayer"),
        ("fr", "profileUnavailable") => {
            Some("Les détails du compte ne sont pas encore disponibles.")
        }
        ("fr", "quotaDescription") => Some(
            "DeepSeek Harness ne peut pas démarrer une nouvelle tâche avec ce compte lorsqu'aucun solde n'est disponible. Souhaitez-vous recharger ? Vous pouvez également recharger plus tard dans Paramètres → Compte.",
        ),
        ("fr", "quotaTitle") => Some("Aucun solde disponible"),
        ("fr", "quotaTopUp") => Some("Recharger"),
        ("fr", "retry") => Some("Connectez-vous à nouveau"),
        ("fr", "sessionExpired") => {
            Some("Vous vous êtes déconnecté de votre compte, veuillez vous reconnecter.")
        }
        ("fr", "settings") => Some("Paramètres"),
        ("fr", "settingsSignedOutDescription") => {
            Some("Connectez-vous à DeepSeek Harness pour obtenir votre clé API dédiée")
        }
        ("fr", "settingsSignedOutTitle") => Some("Vous n'êtes pas connecté à DeepSeek Harness"),
        ("fr", "signIn") => Some("Connectez-vous"),
        ("fr", "signInDescription") => Some("Utilisez votre compte DeepSeek pour commencer."),
        ("fr", "signOut") => Some("Se déconnecter"),
        ("fr", "signOutDescription") => Some(
            "La déconnexion ne supprimera aucune donnée. Vous pouvez vous reconnecter à ce compte.",
        ),
        ("fr", "signOutRunningDescription") => Some(
            "Les tâches sont actuellement en cours d'exécution. La déconnexion les interrompra. Se déconnecter maintenant ?",
        ),
        ("fr", "signOutUnknownDescription") => Some(
            "Impossible de vérifier les tâches en cours d'exécution. La déconnexion peut interrompre les tâches utilisant ce compte. Se déconnecter maintenant ?",
        ),
        ("fr", "signedIn") => Some("Connecté à DeepSeek"),
        ("fr", "signedOut") => Some("Non connecté"),
        ("fr", "timeoutDescription") => Some("Connectez-vous à nouveau pour continuer."),
        ("fr", "timeoutTitle") => Some("La connexion a expiré"),
        ("fr", "topUp") => Some("Recharger"),
        ("fr", "usage") => Some("Afficher l'utilisation"),
        ("fr", "waiting") => Some("Continuez dans votre navigateur"),
        ("de", "accountInfo") => Some("Weitere Kontoinformationen"),
        ("de", "addApiKey") => Some("Fügen Sie den API-Schlüssel hinzu"),
        ("de", "backToHarness") => Some("Zurück zu DeepSeek Harness"),
        ("de", "balance") => Some("Aufgeladenes Guthaben"),
        ("de", "balanceSignedOut") => Some("Melden Sie sich an, um es anzuzeigen"),
        ("de", "balanceUnavailable") => Some("Auf der Plattform ansehen"),
        ("de", "bonusBalance") => Some("Gewährte Balance"),
        ("de", "browserDescription") => {
            Some(", und öffnen Sie es dann in Ihrem Browser, um die Anmeldung abzuschließen.")
        }
        ("de", "browserPrompt") => Some("Seite wurde nicht automatisch geöffnet? "),
        ("de", "browserTitle") => Some("Warten auf die Anmeldung"),
        ("de", "cancel") => Some("Abbrechen"),
        ("de", "close") => Some("Schließen"),
        ("de", "completing") => Some("Anmeldung wird abgeschlossen…"),
        ("de", "contactUs") => Some("Rückmeldung"),
        ("de", "copiedLink") => Some("Link kopiert"),
        ("de", "copyFailed") => Some("Das Kopieren ist fehlgeschlagen"),
        ("de", "copyLink") => Some("Anmeldelink kopieren"),
        ("de", "expired") => Some("Anmeldung abgelaufen. Versuchen Sie es erneut."),
        ("de", "failed") => {
            Some("Der Vorgang konnte nicht abgeschlossen werden. Versuchen Sie es erneut.")
        }
        ("de", "failureTitle") => Some("Konnte mich nicht anmelden"),
        ("de", "initializing") => Some("Anmeldung beginnt…"),
        ("de", "loading") => Some("Laden…"),
        ("de", "loginDescription") => Some(
            "Melden Sie sich bei Ihrem DeepSeek-Konto an oder fügen Sie einen API-Schlüssel hinzu, um loszulegen. Ihre Projekte und Dateien werden lokal gespeichert.",
        ),
        ("de", "loginTitle") => Some("Fangen Sie an"),
        ("de", "menu") => Some("Kontomenü"),
        ("de", "modelSignInRequired") => {
            Some("Modell nicht verfügbar. Bitte melden Sie sich an und versuchen Sie es erneut.")
        }
        ("de", "more") => Some("Mehr"),
        ("de", "nav") => Some("Konto"),
        ("de", "noResponse") => Some(
            "Etwas ist schief gelaufen. Bitte überprüfen Sie Ihre Netzwerkverbindung und versuchen Sie es erneut.",
        ),
        ("de", "onboardingArtworkLocale") => Some("en"),
        ("de", "onboardingBack") => Some("Zurück"),
        ("de", "onboardingBrand") => Some("DeepSeek Harness"),
        ("de", "onboardingCompact") => Some("Nur Ergebnisse"),
        ("de", "onboardingCompactDescription") => Some(
            "Sehen Sie nur die Ergebnisse in einer übersichtlichen, einfachen Benutzeroberfläche",
        ),
        ("de", "onboardingContinue") => Some("Weiter"),
        ("de", "onboardingCredit") => Some("Credits hinzufügen"),
        ("de", "onboardingCreditDescription") => Some(
            "DeepSeek Harness berechnet Credits basierend auf den von Modellen und Tools verwendeten Token. Fügen Sie Credits im Voraus hinzu, damit Ihre Aufgaben ohne Unterbrechung ausgeführt werden können. Ihr Guthaben wird nur verwendet, während der Agent an einer Aufgabe arbeitet.",
        ),
        ("de", "onboardingDetailed") => Some("Ausführliche Informationen"),
        ("de", "onboardingDetailedDescription") => Some(
            "Sehen Sie sich den vollständigen Prozess an, um das Debuggen und die Fehlerbehebung zu vereinfachen",
        ),
        ("de", "onboardingDevelopment") => Some("Codierung und Entwicklung"),
        ("de", "onboardingDevelopmentDescription") => Some(
            "Bearbeiten Sie Code, debuggen Sie Probleme, führen Sie Befehle aus, verwalten Sie Projektdateien und mehr",
        ),
        ("de", "onboardingEnter") => Some("App öffnen"),
        ("de", "onboardingFundedTopUp") => Some("Credits hinzufügen"),
        ("de", "onboardingGoTopUp") => Some("Credits hinzufügen"),
        ("de", "onboardingIntroduction") => Some(
            "DeepSeek Harness arbeitet in einem lokalen Ordner und verwendet Tools zum Lesen und Schreiben von Dateien auf Ihrem Computer. Es kann Ihnen dabei helfen, Informationen zu recherchieren und zu organisieren, Dokumente und Tabellenkalkulationen zu erstellen, Code zu schreiben, Probleme zu beheben und vieles mehr.",
        ),
        ("de", "onboardingKeepSetting") => Some("Setzen Sie die Einrichtung fort"),
        ("de", "onboardingLater") => Some("Weiter"),
        ("de", "onboardingLoading") => Some("Einstellungen werden geladen…"),
        ("de", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness kann ohne Credits keine neuen Aufgaben starten. Sie können sie später unter Einstellungen → Konto hinzufügen.",
        ),
        ("de", "onboardingNoCreditTitle") => Some("Hinzufügen von Credits überspringen?"),
        ("de", "onboardingOffice") => Some("Büro & kreative Arbeit"),
        ("de", "onboardingOfficeDescription") => Some(
            "Bearbeiten Sie Dokumente, organisieren Sie Daten, erstellen Sie Präsentationen und mehr",
        ),
        ("de", "onboardingProcess") => Some("Wie viele Details möchten Sie sehen?"),
        ("de", "onboardingProcessDescription") => Some(
            "Dies ändert nur die Art und Weise, wie der Fortschritt angezeigt wird, nicht jedoch, was DeepSeek Harness tun kann.",
        ),
        ("de", "onboardingPurposeDescription") => {
            Some("Wir passen die Benutzeroberfläche und die Tools an Ihre Arbeitsweise an.")
        }
        ("de", "onboardingPurposePrefix") => Some("Wobei soll "),
        ("de", "onboardingPurposeSuffix") => Some(" Ihnen helfen?"),
        ("de", "onboardingRetry") => Some("Erneut versuchen"),
        ("de", "onboardingSaveFailed") => {
            Some("Die Einstellungen konnten nicht gespeichert werden. Versuchen Sie es erneut.")
        }
        ("de", "onboardingSkip") => Some("Überspringen"),
        ("de", "onboardingSkipDescription") => Some(
            "Sie können jederzeit unter Einstellungen → Allgemein ändern, wie Fortschritt, Leistung und Nutzung angezeigt werden, oder Codierungstools aktivieren.",
        ),
        ("de", "onboardingSkipTitle") => Some("Einrichtung überspringen?"),
        ("de", "onboardingStandard") => Some("Wichtige Details"),
        ("de", "onboardingStandardDescription") => Some(
            "Konzentrieren Sie sich auf die Ergebnisse und zeigen Sie nur die wichtigsten Schritte und Aktionen",
        ),
        ("de", "onboardingStart") => Some("Fangen Sie an"),
        ("de", "onboardingTopUp") => Some("Credits hinzufügen"),
        ("de", "onboardingUnderstood") => Some("Verstanden"),
        ("de", "onboardingWelcome") => Some("Willkommen bei"),
        ("de", "open") => Some("Browser öffnen"),
        ("de", "platformFailed") => {
            Some("Der Vorgang konnte nicht abgeschlossen werden. Versuchen Sie es erneut.")
        }
        ("de", "platformRetry") => Some("Erneut versuchen"),
        ("de", "profileUnavailable") => Some("Kontodaten sind noch nicht verfügbar."),
        ("de", "quotaDescription") => Some(
            "DeepSeek Harness kann mit diesem Konto keine neue Aufgabe starten, wenn kein Guthaben verfügbar ist. Möchten Sie aufladen? Sie können das Guthaben auch später unter Einstellungen → Konto aufladen.",
        ),
        ("de", "quotaTitle") => Some("Kein Guthaben verfügbar"),
        ("de", "quotaTopUp") => Some("Auffüllen"),
        ("de", "retry") => Some("Melden Sie sich erneut an"),
        ("de", "sessionExpired") => {
            Some("Sie haben sich von Ihrem Konto abgemeldet. Bitte melden Sie sich erneut an.")
        }
        ("de", "settings") => Some("Einstellungen"),
        ("de", "settingsSignedOutDescription") => Some(
            "Melden Sie sich bei DeepSeek Harness an, um Ihren dedizierten API-Schlüssel zu erhalten",
        ),
        ("de", "settingsSignedOutTitle") => Some("Sie sind nicht bei DeepSeek Harness angemeldet"),
        ("de", "signIn") => Some("Melden Sie sich an"),
        ("de", "signInDescription") => Some("Verwenden Sie Ihr DeepSeek-Konto, um loszulegen."),
        ("de", "signOut") => Some("Abmelden"),
        ("de", "signOutDescription") => Some(
            "Durch das Abmelden werden keine Daten gelöscht. Sie können sich erneut bei diesem Konto anmelden.",
        ),
        ("de", "signOutRunningDescription") => Some(
            "Derzeit werden Aufgaben ausgeführt. Durch das Abmelden werden sie unterbrochen. Jetzt abmelden?",
        ),
        ("de", "signOutUnknownDescription") => Some(
            "Laufende Aufgaben konnten nicht überprüft werden. Durch das Abmelden werden möglicherweise Aufgaben mit diesem Konto unterbrochen. Jetzt abmelden?",
        ),
        ("de", "signedIn") => Some("Angemeldet bei DeepSeek"),
        ("de", "signedOut") => Some("Nicht angemeldet"),
        ("de", "timeoutDescription") => Some("Melden Sie sich erneut an, um fortzufahren."),
        ("de", "timeoutTitle") => Some("Zeitüberschreitung bei der Anmeldung"),
        ("de", "topUp") => Some("Auffüllen"),
        ("de", "usage") => Some("Nutzung anzeigen"),
        ("de", "waiting") => Some("Fahren Sie in Ihrem Browser fort"),
        ("ru", "accountInfo") => Some("Дополнительная информация об аккаунте"),
        ("ru", "addApiKey") => Some("Добавить ключ API"),
        ("ru", "backToHarness") => Some("Вернуться к DeepSeek Harness"),
        ("ru", "balance") => Some("Пополненный баланс"),
        ("ru", "balanceSignedOut") => Some("Войдите, чтобы просмотреть"),
        ("ru", "balanceUnavailable") => Some("Посмотреть на платформе"),
        ("ru", "bonusBalance") => Some("Предоставленный баланс"),
        ("ru", "browserDescription") => {
            Some(", затем откройте его в браузере, чтобы завершить вход.")
        }
        ("ru", "browserPrompt") => Some("Страница не открылась автоматически? "),
        ("ru", "browserTitle") => Some("Ожидание входа в систему"),
        ("ru", "cancel") => Some("Отмена"),
        ("ru", "close") => Some("Закрыть"),
        ("ru", "completing") => Some("Завершение входа…"),
        ("ru", "contactUs") => Some("Обратная связь"),
        ("ru", "copiedLink") => Some("Ссылка скопирована"),
        ("ru", "copyFailed") => Some("Не удалось скопировать"),
        ("ru", "copyLink") => Some("Скопировать ссылку для входа"),
        ("ru", "expired") => Some("Срок действия входа истек. Попробуйте еще раз."),
        ("ru", "failed") => Some("Не удалось завершить операцию. Попробуйте еще раз."),
        ("ru", "failureTitle") => Some("Не удалось войти в систему"),
        ("ru", "initializing") => Some("Начинаем вход…"),
        ("ru", "loading") => Some("Загрузка…"),
        ("ru", "loginDescription") => Some(
            "Войдите в свою учетную запись DeepSeek или добавьте ключ API, чтобы начать. Ваши проекты и файлы хранятся локально.",
        ),
        ("ru", "loginTitle") => Some("Начать"),
        ("ru", "menu") => Some("Меню аккаунта"),
        ("ru", "modelSignInRequired") => {
            Some("Модель недоступна. Пожалуйста, войдите в систему и повторите попытку.")
        }
        ("ru", "more") => Some("Ещё"),
        ("ru", "nav") => Some("Аккаунт"),
        ("ru", "noResponse") => Some(
            "Что-то пошло не так. Пожалуйста, проверьте сетевое соединение и повторите попытку.",
        ),
        ("ru", "onboardingArtworkLocale") => Some("en"),
        ("ru", "onboardingBack") => Some("Назад"),
        ("ru", "onboardingBrand") => Some("DeepSeek Harness"),
        ("ru", "onboardingCompact") => Some("Только результаты"),
        ("ru", "onboardingCompactDescription") => {
            Some("Смотрите только результаты в понятном и простом интерфейсе")
        }
        ("ru", "onboardingContinue") => Some("Продолжить"),
        ("ru", "onboardingCredit") => Some("Добавить кредиты"),
        ("ru", "onboardingCreditDescription") => Some(
            "DeepSeek Harness взимает кредиты на основе токенов, используемых моделями и инструментами. Добавляйте кредиты заранее, чтобы ваши задачи выполнялись без перебоев. Ваш баланс используется только пока агент работает над задачей.",
        ),
        ("ru", "onboardingDetailed") => Some("Полная информация"),
        ("ru", "onboardingDetailedDescription") => {
            Some("Ознакомьтесь с полным процессом для упрощения отладки и устранения неполадок.")
        }
        ("ru", "onboardingDevelopment") => Some("Кодирование и разработка"),
        ("ru", "onboardingDevelopmentDescription") => Some(
            "Редактируйте код, устраняйте проблемы, запускайте команды, управляйте файлами проекта и многое другое.",
        ),
        ("ru", "onboardingEnter") => Some("Открыть приложение"),
        ("ru", "onboardingFundedTopUp") => Some("Добавить кредиты"),
        ("ru", "onboardingGoTopUp") => Some("Добавить кредиты"),
        ("ru", "onboardingIntroduction") => Some(
            "DeepSeek Harness работает в локальной папке и использует инструменты для чтения и записи файлов на вашем компьютере. Он может помочь вам исследовать и систематизировать информацию, создавать документы и таблицы, писать код, устранять неполадки и многое другое.",
        ),
        ("ru", "onboardingKeepSetting") => Some("Продолжить настройку"),
        ("ru", "onboardingLater") => Some("Далее"),
        ("ru", "onboardingLoading") => Some("Загрузка настроек…"),
        ("ru", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness не может начинать новые задачи без кредитов. Вы можете добавить их позже в «Настройки» → «Аккаунт».",
        ),
        ("ru", "onboardingNoCreditTitle") => Some("Пропустить добавление кредитов?"),
        ("ru", "onboardingOffice") => Some("Офис и творческая работа"),
        ("ru", "onboardingOfficeDescription") => Some(
            "Редактируйте документы, систематизируйте данные, создавайте презентации и многое другое.",
        ),
        ("ru", "onboardingProcess") => Some("Насколько подробно показывать процесс работы?"),
        ("ru", "onboardingProcessDescription") => Some(
            "Это меняет только способ отображения прогресса, а не возможности DeepSeek Harness.",
        ),
        ("ru", "onboardingPurposeDescription") => {
            Some("Мы адаптируем интерфейс и инструменты под ваш стиль работы.")
        }
        ("ru", "onboardingPurposePrefix") => Some("С чем "),
        ("ru", "onboardingPurposeSuffix") => Some(" должен вам помочь?"),
        ("ru", "onboardingRetry") => Some("Повторить"),
        ("ru", "onboardingSaveFailed") => {
            Some("Не удалось сохранить настройки. Попробуйте еще раз.")
        }
        ("ru", "onboardingSkip") => Some("Пропустить"),
        ("ru", "onboardingSkipDescription") => Some(
            "Вы можете изменить способ отображения прогресса, производительности и использования или включить инструменты программирования в любое время в «Настройки» → «Основные».",
        ),
        ("ru", "onboardingSkipTitle") => Some("Пропустить настройку?"),
        ("ru", "onboardingStandard") => Some("Ключевые детали"),
        ("ru", "onboardingStandardDescription") => {
            Some("Сосредоточьтесь на результатах, показывая только самые важные шаги и действия.")
        }
        ("ru", "onboardingStart") => Some("Начать"),
        ("ru", "onboardingTopUp") => Some("Добавить кредиты"),
        ("ru", "onboardingUnderstood") => Some("понял"),
        ("ru", "onboardingWelcome") => Some("Добро пожаловать в"),
        ("ru", "open") => Some("Открыть браузер"),
        ("ru", "platformFailed") => Some("Не удалось завершить операцию. Попробуйте еще раз."),
        ("ru", "platformRetry") => Some("Повторить"),
        ("ru", "profileUnavailable") => Some("Детали аккаунта пока недоступны."),
        ("ru", "quotaDescription") => Some(
            "DeepSeek Harness не может запустить новую задачу с этой учетной записью, если на ней нет баланса. Хотите пополнить счет? Вы также можете пополнить счет позже в «Настройки» → «Аккаунт».",
        ),
        ("ru", "quotaTitle") => Some("Нет доступного баланса"),
        ("ru", "quotaTopUp") => Some("Пополнить"),
        ("ru", "retry") => Some("Войдите снова"),
        ("ru", "sessionExpired") => {
            Some("Вы вышли из своей учетной записи, пожалуйста, войдите снова.")
        }
        ("ru", "settings") => Some("Настройки"),
        ("ru", "settingsSignedOutDescription") => {
            Some("Войдите в DeepSeek Harness, чтобы получить специальный ключ API.")
        }
        ("ru", "settingsSignedOutTitle") => Some("Вы не вошли в DeepSeek Harness."),
        ("ru", "signIn") => Some("Войти"),
        ("ru", "signInDescription") => {
            Some("Используйте свою учетную запись DeepSeek, чтобы начать.")
        }
        ("ru", "signOut") => Some("Выйти"),
        ("ru", "signOutDescription") => Some(
            "Выход из системы не приведет к удалению данных. Вы можете снова войти в эту учетную запись.",
        ),
        ("ru", "signOutRunningDescription") => {
            Some("Задачи в настоящее время выполняются. Выход из системы прервет их. Выйти сейчас?")
        }
        ("ru", "signOutUnknownDescription") => Some(
            "Не удалось проверить запущенные задачи. Выход из системы может прервать выполнение задач с использованием этой учетной записи. Выйти сейчас?",
        ),
        ("ru", "signedIn") => Some("Вошёл в DeepSeek"),
        ("ru", "signedOut") => Some("Не авторизован"),
        ("ru", "timeoutDescription") => Some("Войдите еще раз, чтобы продолжить."),
        ("ru", "timeoutTitle") => Some("Время входа в систему истекло"),
        ("ru", "topUp") => Some("Пополнить"),
        ("ru", "usage") => Some("Посмотреть использование"),
        ("ru", "waiting") => Some("Продолжить в браузере"),
        ("pt", "accountInfo") => Some("Mais informações da conta"),
        ("pt", "addApiKey") => Some("Adicionar chave API"),
        ("pt", "backToHarness") => Some("Voltar para DeepSeek Harness"),
        ("pt", "balance") => Some("Saldo reabastecido"),
        ("pt", "balanceSignedOut") => Some("Faça login para ver"),
        ("pt", "balanceUnavailable") => Some("Ver na plataforma"),
        ("pt", "bonusBalance") => Some("Saldo concedido"),
        ("pt", "browserDescription") => Some("e abra-o no navegador para concluir o login."),
        ("pt", "browserPrompt") => Some("A página não abriu automaticamente? "),
        ("pt", "browserTitle") => Some("Aguardando login"),
        ("pt", "cancel") => Some("Cancelar"),
        ("pt", "close") => Some("Fechar"),
        ("pt", "completing") => Some("Concluindo login…"),
        ("pt", "contactUs") => Some("Comentários"),
        ("pt", "copiedLink") => Some("Link copiado"),
        ("pt", "copyFailed") => Some("Falha na cópia"),
        ("pt", "copyLink") => Some("Copiar link de login"),
        ("pt", "expired") => Some("O login expirou. Tente novamente."),
        ("pt", "failed") => Some("Não foi possível concluir a operação. Tente novamente."),
        ("pt", "failureTitle") => Some("Não foi possível fazer login"),
        ("pt", "initializing") => Some("Iniciando login…"),
        ("pt", "loading") => Some("Carregando…"),
        ("pt", "loginDescription") => Some(
            "Faça login em sua conta DeepSeek ou adicione uma chave API para começar. Seus projetos e arquivos são armazenados localmente.",
        ),
        ("pt", "loginTitle") => Some("Comece"),
        ("pt", "menu") => Some("Menu da conta"),
        ("pt", "modelSignInRequired") => Some("Modelo indisponível. Faça login e tente novamente."),
        ("pt", "more") => Some("Mais"),
        ("pt", "nav") => Some("Conta"),
        ("pt", "noResponse") => {
            Some("Algo deu errado. Verifique sua conexão de rede e tente novamente.")
        }
        ("pt", "onboardingArtworkLocale") => Some("en"),
        ("pt", "onboardingBack") => Some("Voltar"),
        ("pt", "onboardingBrand") => Some("DeepSeek Harness"),
        ("pt", "onboardingCompact") => Some("Somente resultados"),
        ("pt", "onboardingCompactDescription") => {
            Some("Veja apenas os resultados em uma interface limpa e simples")
        }
        ("pt", "onboardingContinue") => Some("Continuar"),
        ("pt", "onboardingCredit") => Some("Adicionar créditos"),
        ("pt", "onboardingCreditDescription") => Some(
            "DeepSeek Harness cobra créditos com base nos tokens usados pelos modelos e ferramentas. Adicione créditos antecipadamente para manter suas tarefas funcionando sem interrupção. Seu saldo só é usado enquanto o agente está trabalhando em uma tarefa.",
        ),
        ("pt", "onboardingDetailed") => Some("Detalhes completos"),
        ("pt", "onboardingDetailedDescription") => {
            Some("Veja o processo completo para depuração e solução de problemas mais fáceis")
        }
        ("pt", "onboardingDevelopment") => Some("Codificação e desenvolvimento"),
        ("pt", "onboardingDevelopmentDescription") => Some(
            "Edite código, depure problemas, execute comandos, gerencie arquivos de projeto e muito mais",
        ),
        ("pt", "onboardingEnter") => Some("Abrir aplicativo"),
        ("pt", "onboardingFundedTopUp") => Some("Adicionar créditos"),
        ("pt", "onboardingGoTopUp") => Some("Adicionar créditos"),
        ("pt", "onboardingIntroduction") => Some(
            "DeepSeek Harness funciona em uma pasta local e usa ferramentas para ler e gravar arquivos no seu computador. Ele pode ajudá-lo a pesquisar e organizar informações, criar documentos e planilhas, escrever códigos, solucionar problemas e muito mais.",
        ),
        ("pt", "onboardingKeepSetting") => Some("Continuar configuração"),
        ("pt", "onboardingLater") => Some("Próximo"),
        ("pt", "onboardingLoading") => Some("Carregando configurações…"),
        ("pt", "onboardingNoCreditDescription") => Some(
            "DeepSeek Harness não pode iniciar novas tarefas sem créditos. Você pode adicioná-los posteriormente em Configurações → Conta.",
        ),
        ("pt", "onboardingNoCreditTitle") => Some("Pular a adição de créditos?"),
        ("pt", "onboardingOffice") => Some("Escritório e trabalho criativo"),
        ("pt", "onboardingOfficeDescription") => {
            Some("Edite documentos, organize dados, crie apresentações e muito mais")
        }
        ("pt", "onboardingProcess") => Some("Quantos detalhes você gostaria de ver?"),
        ("pt", "onboardingProcessDescription") => Some(
            "Isso altera apenas a forma como o progresso é mostrado, e não o que DeepSeek Harness pode fazer.",
        ),
        ("pt", "onboardingPurposeDescription") => {
            Some("Adaptaremos a interface e as ferramentas à sua maneira de trabalhar.")
        }
        ("pt", "onboardingPurposePrefix") => Some("Em que você quer que "),
        ("pt", "onboardingPurposeSuffix") => Some(" ajude?"),
        ("pt", "onboardingRetry") => Some("Tentar novamente"),
        ("pt", "onboardingSaveFailed") => {
            Some("Não foi possível salvar as configurações. Tente novamente.")
        }
        ("pt", "onboardingSkip") => Some("Pular"),
        ("pt", "onboardingSkipDescription") => Some(
            "Você pode alterar a forma como o progresso, o desempenho e o uso são exibidos ou ativar as ferramentas de codificação a qualquer momento em Configurações → Geral.",
        ),
        ("pt", "onboardingSkipTitle") => Some("Ignorar configuração?"),
        ("pt", "onboardingStandard") => Some("Detalhes principais"),
        ("pt", "onboardingStandardDescription") => {
            Some("Foco nos resultados, mostrando apenas as etapas e ações mais importantes")
        }
        ("pt", "onboardingStart") => Some("Comece"),
        ("pt", "onboardingTopUp") => Some("Adicionar créditos"),
        ("pt", "onboardingUnderstood") => Some("Entendi"),
        ("pt", "onboardingWelcome") => Some("Bem-vindo ao"),
        ("pt", "open") => Some("Abra o navegador"),
        ("pt", "platformFailed") => Some("Não foi possível concluir a operação. Tente novamente."),
        ("pt", "platformRetry") => Some("Tentar novamente"),
        ("pt", "profileUnavailable") => Some("Os detalhes da conta ainda não estão disponíveis."),
        ("pt", "quotaDescription") => Some(
            "DeepSeek Harness não pode iniciar uma nova tarefa com esta conta quando não houver saldo disponível. Você gostaria de recarregar? Você também pode recarregar mais tarde em Configurações → Conta.",
        ),
        ("pt", "quotaTitle") => Some("Nenhum saldo disponível"),
        ("pt", "quotaTopUp") => Some("Recarregar"),
        ("pt", "retry") => Some("Faça login novamente"),
        ("pt", "sessionExpired") => Some("Você saiu da sua conta, faça login novamente."),
        ("pt", "settings") => Some("Configurações"),
        ("pt", "settingsSignedOutDescription") => {
            Some("Faça login em DeepSeek Harness para obter sua chave API dedicada")
        }
        ("pt", "settingsSignedOutTitle") => Some("Você não está conectado a DeepSeek Harness"),
        ("pt", "signIn") => Some("Faça login"),
        ("pt", "signInDescription") => Some("Use sua conta DeepSeek para começar."),
        ("pt", "signOut") => Some("Sair"),
        ("pt", "signOutDescription") => {
            Some("Sair não excluirá nenhum dado. Você pode fazer login nesta conta novamente.")
        }
        ("pt", "signOutRunningDescription") => {
            Some("As tarefas estão em execução no momento. Sair irá interrompê-los. Sair agora?")
        }
        ("pt", "signOutUnknownDescription") => Some(
            "Não foi possível verificar as tarefas em execução. Sair pode interromper tarefas usando esta conta. Sair agora?",
        ),
        ("pt", "signedIn") => Some("Conectado em DeepSeek"),
        ("pt", "signedOut") => Some("Não conectado"),
        ("pt", "timeoutDescription") => Some("Faça login novamente para continuar."),
        ("pt", "timeoutTitle") => Some("O tempo limite de login expirou"),
        ("pt", "topUp") => Some("Recarregar"),
        ("pt", "usage") => Some("Ver uso"),
        ("pt", "waiting") => Some("Continue no seu navegador"),
        _ => None,
    }
}
