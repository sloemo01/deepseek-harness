//! Copy from the Models client dictionaries; keys and line breaks are preserved.

use dsh_ui_prelude::Locale;

/// Labels and messages used by the Models onboarding dialogs.
pub struct OnboardingCopy {
    /// The `welcomeTitle` locale entry.
    pub welcome_title: &'static str,
    /// The `welcomeBody` locale entry.
    pub welcome_body: &'static str,
    /// The `welcomeContinue` locale entry.
    pub welcome_continue: &'static str,
    /// The `welcomeError` locale entry.
    pub welcome_error: &'static str,
    /// The `onboardingTitle` locale entry.
    pub onboarding_title: &'static str,
    /// The `onboardingDescription` locale entry.
    pub onboarding_description: &'static str,
    /// The `onboardingLater` locale entry.
    pub onboarding_later: &'static str,
    /// The `onboardingSave` locale entry.
    pub onboarding_save: &'static str,
    /// The `onboardingSaving` locale entry.
    pub onboarding_saving: &'static str,
}

/// Return all onboarding messages in the application's active locale.
pub fn onboarding_copy(locale: Locale) -> &'static OnboardingCopy {
    match locale {
        Locale::En => &OnboardingCopy {
            welcome_title: "Preview Notice",
            welcome_body: "DeepSeek Harness 0.2 is still in preview, and many areas need continued improvement and refinement. We welcome feedback and suggestions from all developers and users. The new desktop app now targets a broad range of users, while developer-related advanced features can be enabled in the settings. DeepSeek Harness’s product features and plugin APIs are expected to continue rapid iteration and evolution, and will gradually stabilize over time.\n\nWe look forward to exploring the limits of intelligence together with users and developers around the world, building on open-source, reusable, and composable infrastructure. We welcome everyone to bring their ideas to life with DeepSeek Harness and participate in the community to enrich the plugin ecosystem.",
            welcome_continue: "Continue",
            welcome_error: "The acknowledgement could not be saved. Please try again.",
            onboarding_title: "Add an API key to get started",
            onboarding_description: "Configure the official DeepSeek provider to start building.",
            onboarding_later: "Configure later",
            onboarding_save: "Save and continue",
            onboarding_saving: "Saving…",
        },
        Locale::Zh => &OnboardingCopy {
            welcome_title: "预览版说明",
            welcome_body: "DeepSeek Harness 目前的 0.2 版本仍处于预览阶段，还有许多地方需要持续改进和打磨，希望听取广大开发者和用户的反馈建议。现在，新的桌面端面向广泛用户，开发者相关的进阶功能可在配置中开启使用。预计 DeepSeek Harness 的产品功能以及插件 API 都会继续快速迭代、持续演化，并逐渐趋于稳定。\n\n我们期待与全球用户和开发者一起，在开源、可复用、可组合的基础设施之上，共同探索智能上限。欢迎大家用 DeepSeek Harness 将想法变成现实，与社区一起丰富插件生态。",
            welcome_continue: "继续",
            welcome_error: "暂时无法保存确认状态，请重试。",
            onboarding_title: "添加一个 API Key 开始使用",
            onboarding_description: "配置 DeepSeek 官方模型，即可开始使用。",
            onboarding_later: "稍后配置",
            onboarding_save: "保存并继续",
            onboarding_saving: "保存中…",
        },
        Locale::Ja => &OnboardingCopy {
            welcome_title: "プレビューに関するお知らせ",
            welcome_body: "DeepSeek Harness 0.2はまだプレビュー版であり、多くの領域で継続的な改善と洗練が必要です。開発者とユーザーの皆さまからのフィードバックとご提案を歓迎します。新しいデスクトップアプリは幅広いユーザーを対象としていますが、開発者向けの高度な機能は設定で有効にできます。DeepSeek Harnessの製品機能とプラグインAPIは今後も急速な反復と進化を続け、徐々に安定していく見込みです。\n\nオープンソースで再利用可能かつ組み合わせ可能なインフラストラクチャを基盤に、世界中のユーザーと開発者と共に知能の限界を探求していくことを楽しみにしています。皆さまがDeepSeek Harnessでアイデアを形にし、コミュニティに参加してプラグインエコシステムを豊かにしてくださることを歓迎します。",
            welcome_continue: "続ける",
            welcome_error: "確認を保存できませんでした。もう一度お試しください。",
            onboarding_title: "APIキーを追加して始める",
            onboarding_description: "公式のDeepSeekプロバイダーを設定して開発を始めましょう。",
            onboarding_later: "後で設定",
            onboarding_save: "保存して続ける",
            onboarding_saving: "保存中…",
        },
        Locale::Es => &OnboardingCopy {
            welcome_title: "Aviso previo",
            welcome_body: "DeepSeek Harness 0.2 aún está en versión preliminar y muchas áreas necesitan mejoras y refinamientos continuos. Agradecemos los comentarios y sugerencias de todos los desarrolladores y usuarios. La nueva aplicación de escritorio ahora está dirigida a una amplia gama de usuarios, mientras que las funciones avanzadas relacionadas con los desarrolladores se pueden habilitar en la configuración. Se espera que las características del producto y las API de complementos de DeepSeek Harness continúen con una rápida iteración y evolución, y se estabilicen gradualmente con el tiempo.\n\nEsperamos explorar los límites de la inteligencia junto con usuarios y desarrolladores de todo el mundo, basándose en una infraestructura de código abierto, reutilizable y componible. Invitamos a todos a dar vida a sus ideas con DeepSeek Harness y participar en la comunidad para enriquecer el ecosistema de complementos.",
            welcome_continue: "Continuar",
            welcome_error: "El reconocimiento no se pudo guardar. Por favor inténtalo de nuevo.",
            onboarding_title: "Agregue una clave API para comenzar",
            onboarding_description: "Configure el proveedor oficial DeepSeek para comenzar a construir.",
            onboarding_later: "Configurar más tarde",
            onboarding_save: "Guardar y continuar",
            onboarding_saving: "Guardando…",
        },
        Locale::Fr => &OnboardingCopy {
            welcome_title: "Avis d'aperçu",
            welcome_body: "DeepSeek Harness 0.2 est toujours en version préliminaire et de nombreux domaines nécessitent une amélioration et un perfectionnement continus. Nous apprécions les commentaires et suggestions de tous les développeurs et utilisateurs. La nouvelle application de bureau cible désormais un large éventail d'utilisateurs, tandis que les fonctionnalités avancées liées aux développeurs peuvent être activées dans les paramètres. Les fonctionnalités du produit et les API de plug-in de DeepSeek Harness devraient poursuivre leurs itérations et leur évolution rapides, et se stabiliseront progressivement au fil du temps. \n\nNous sommes impatients d'explorer les limites de l'intelligence avec les utilisateurs et les développeurs du monde entier, en nous appuyant sur une infrastructure open source, réutilisable et composable. Nous invitons chacun à donner vie à ses idées avec DeepSeek Harness et à participer à la communauté pour enrichir l'écosystème des plugins.",
            welcome_continue: "Continuer",
            welcome_error: "L'accusé de réception n'a pas pu être enregistré. Veuillez réessayer.",
            onboarding_title: "Ajoutez une clé API pour commencer",
            onboarding_description: "Configurez le fournisseur officiel DeepSeek pour commencer la construction.",
            onboarding_later: "Configurer plus tard",
            onboarding_save: "Enregistrer et continuer",
            onboarding_saving: "Sauvegarde…",
        },
        Locale::De => &OnboardingCopy {
            welcome_title: "Vorschauhinweis",
            welcome_body: "DeepSeek Harness 0.2 befindet sich noch in der Vorschau und viele Bereiche müssen weiter verbessert und verfeinert werden. Wir freuen uns über Feedback und Vorschläge aller Entwickler und Benutzer. Die neue Desktop-App richtet sich nun an ein breites Nutzerspektrum, während entwicklerbezogene erweiterte Funktionen in den Einstellungen aktiviert werden können. Es wird erwartet, dass die Produktfunktionen und Plugin-APIs von DeepSeek Harness ihre schnelle Iteration und Weiterentwicklung fortsetzen und sich im Laufe der Zeit allmählich stabilisieren. Wir heißen jeden willkommen, seine Ideen mit DeepSeek Harness zum Leben zu erwecken und sich an der Community zu beteiligen, um das Plugin-Ökosystem zu bereichern.",
            welcome_continue: "Weiter",
            welcome_error: "Die Bestätigung konnte nicht gespeichert werden. Bitte versuchen Sie es erneut.",
            onboarding_title: "Fügen Sie einen API-Schlüssel hinzu, um loszulegen",
            onboarding_description: "Konfigurieren Sie den offiziellen DeepSeek-Anbieter, um mit der Erstellung zu beginnen.",
            onboarding_later: "Später konfigurieren",
            onboarding_save: "Speichern und fortfahren",
            onboarding_saving: "Speichern…",
        },
        Locale::Ru => &OnboardingCopy {
            welcome_title: "Уведомление о предварительном просмотре",
            welcome_body: "DeepSeek Harness 0.2 все еще находится в предварительной версии, и многие области нуждаются в дальнейшем улучшении и доработке. Мы приветствуем отзывы и предложения от всех разработчиков и пользователей. Новое настольное приложение теперь ориентировано на широкий круг пользователей, а расширенные функции, связанные с разработчиком, можно включить в настройках. Ожидается, что функции продукта DeepSeek Harness и API-интерфейсы плагинов будут продолжать быстро меняться и развиваться и со временем будут постепенно стабилизироваться. \n\nМы надеемся изучить пределы интеллекта вместе с пользователями и разработчиками по всему миру, опираясь на многоразовую и компонуемую инфраструктуру с открытым исходным кодом. Мы приглашаем всех воплотить свои идеи в жизнь с помощью DeepSeek Harness и принять участие в сообществе, чтобы обогатить экосистему плагинов.",
            welcome_continue: "Продолжить",
            welcome_error: "Не удалось сохранить подтверждение. Пожалуйста, попробуйте еще раз.",
            onboarding_title: "Добавьте ключ API, чтобы начать работу.",
            onboarding_description: "Настройте официального поставщика DeepSeek, чтобы начать сборку.",
            onboarding_later: "Настроить позже",
            onboarding_save: "Сохранить и продолжить",
            onboarding_saving: "Сохранение…",
        },
        Locale::Pt => &OnboardingCopy {
            welcome_title: "Aviso de visualização",
            welcome_body: "DeepSeek Harness 0.2 ainda está em versão prévia e muitas áreas precisam de melhorias e refinamentos contínuos. Agradecemos comentários e sugestões de todos os desenvolvedores e usuários. O novo aplicativo de desktop agora é direcionado a uma ampla gama de usuários, enquanto recursos avançados relacionados ao desenvolvedor podem ser habilitados nas configurações. Espera-se que os recursos do produto e as APIs de plug-in do DeepSeek Harness continuem com rápida iteração e evolução e se estabilizem gradualmente ao longo do tempo.\n\nEsperamos explorar os limites da inteligência junto com usuários e desenvolvedores em todo o mundo, desenvolvendo uma infraestrutura de código aberto, reutilizável e combinável. Convidamos todos a dar vida às suas ideias com DeepSeek Harness e participar da comunidade para enriquecer o ecossistema de plug-ins.",
            welcome_continue: "Continuar",
            welcome_error: "A confirmação não pôde ser salva. Por favor, tente novamente.",
            onboarding_title: "Adicione uma chave API para começar",
            onboarding_description: "Configure o provedor DeepSeek oficial para começar a compilar.",
            onboarding_later: "Configurar mais tarde",
            onboarding_save: "Salvar e continuar",
            onboarding_saving: "Salvando…",
        },
    }
}
