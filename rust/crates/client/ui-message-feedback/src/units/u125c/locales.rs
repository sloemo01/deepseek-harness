use dsh_ui_prelude::Locale;

use super::types::FeedbackCategory;

/// Locale-owned feedback copy. Strings are verbatim migrations of the browser dictionaries.
#[derive(Clone, Copy, Debug)]
pub struct FeedbackCopy {
    pub action_like: &'static str,
    pub action_like_active: &'static str,
    pub action_dislike: &'static str,
    pub action_dislike_active: &'static str,
    pub dialog_title: &'static str,
    pub dialog_categories: &'static str,
    pub dialog_detail: &'static str,
    pub dialog_hint: &'static str,
    pub category_task_result: &'static str,
    pub category_instruction_following: &'static str,
    pub category_product_interaction: &'static str,
    pub category_service_stability: &'static str,
    pub category_resource_cost: &'static str,
    pub category_security_privacy_permission: &'static str,
    pub category_other: &'static str,
    pub toast_recorded: &'static str,
    pub error_conflict: &'static str,
    pub error_load: &'static str,
    pub error_generic: &'static str,
    pub error_note_too_large: &'static str,
}

impl FeedbackCopy {
    pub fn category(&self, category: FeedbackCategory) -> &'static str {
        match category {
            FeedbackCategory::TaskResult => self.category_task_result,
            FeedbackCategory::InstructionFollowing => self.category_instruction_following,
            FeedbackCategory::ProductInteraction => self.category_product_interaction,
            FeedbackCategory::ServiceStability => self.category_service_stability,
            FeedbackCategory::ResourceCost => self.category_resource_cost,
            FeedbackCategory::SecurityPrivacyPermission => {
                self.category_security_privacy_permission
            }
            FeedbackCategory::Other => self.category_other,
        }
    }

    pub fn failure(&self, code: &str) -> &'static str {
        match code {
            "version-conflict" => self.error_conflict,
            "note-too-large" => self.error_note_too_large,
            _ => self.error_generic,
        }
    }
}

pub const ZH: FeedbackCopy = FeedbackCopy {
    action_like: "好的回答",
    action_like_active: "取消标记",
    action_dislike: "有问题的回答",
    action_dislike_active: "取消标记",
    dialog_title: "提交反馈",
    dialog_categories: "反馈分类",
    dialog_detail: "反馈详情",
    dialog_hint: "填写详情以帮助我们改进体验，提交内容会包括当前对话的日志",
    category_task_result: "任务结果",
    category_instruction_following: "指令理解与遵循",
    category_product_interaction: "产品功能与交互",
    category_service_stability: "稳定性和速度",
    category_resource_cost: "资源使用与费用",
    category_security_privacy_permission: "安全隐私与权限",
    category_other: "其他",
    toast_recorded: "感谢你的反馈",
    error_conflict: "这条反馈已在别处改动，已显示最新状态",
    error_load: "反馈状态加载失败",
    error_generic: "反馈保存失败",
    error_note_too_large: "描述太长，请缩短后再提交",
};

pub const EN: FeedbackCopy = FeedbackCopy {
    action_like: "Good response",
    action_like_active: "Remove rating",
    action_dislike: "Bad response",
    action_dislike_active: "Remove rating",
    dialog_title: "Submit feedback",
    dialog_categories: "Feedback category",
    dialog_detail: "Feedback details",
    dialog_hint: "Add details to help us improve. Your submission will include the current conversation log.",
    category_task_result: "Task result",
    category_instruction_following: "Instruction understanding and following",
    category_product_interaction: "Product features and interaction",
    category_service_stability: "Stability and speed",
    category_resource_cost: "Resource usage and cost",
    category_security_privacy_permission: "Security, privacy, and permissions",
    category_other: "Other",
    toast_recorded: "Thanks for your feedback",
    error_conflict: "This feedback changed elsewhere; the latest state is shown",
    error_load: "Could not load feedback",
    error_generic: "Could not save feedback",
    error_note_too_large: "The description is too long; shorten it and submit again",
};

pub const JA: FeedbackCopy = FeedbackCopy {
    action_like: "良い回答",
    action_like_active: "評価を取り消す",
    action_dislike: "悪い回答",
    action_dislike_active: "評価を取り消す",
    dialog_title: "フィードバックを送信",
    dialog_categories: "フィードバックのカテゴリ",
    dialog_detail: "フィードバックの詳細",
    dialog_hint: "改善のため詳細を追加してください。現在の会話ログが送信内容に含まれます。",
    category_task_result: "タスク結果",
    category_instruction_following: "指示の理解と遵守",
    category_product_interaction: "製品機能と操作",
    category_service_stability: "安定性と速度",
    category_resource_cost: "リソース使用量とコスト",
    category_security_privacy_permission: "セキュリティ、プライバシー、権限",
    category_other: "その他",
    toast_recorded: "フィードバックありがとうございます",
    error_conflict: "このフィードバックは別の場所で変更されました。最新の状態を表示しています",
    error_load: "フィードバックを読み込めませんでした",
    error_generic: "フィードバックを保存できませんでした",
    error_note_too_large: "説明が長すぎます。短くして再送信してください",
};

pub const ES: FeedbackCopy = FeedbackCopy {
    action_like: "buena respuesta",
    action_like_active: "Eliminar calificación",
    action_dislike: "Mala respuesta",
    action_dislike_active: "Eliminar calificación",
    dialog_title: "Enviar comentarios",
    dialog_categories: "Categoría de comentarios",
    dialog_detail: "Detalles de comentarios",
    dialog_hint: "Añade detalles para ayudarnos a mejorar. Su envío incluirá el registro de conversación actual.",
    category_task_result: "Resultado de la tarea",
    category_instruction_following: "Comprensión y seguimiento de instrucciones.",
    category_product_interaction: "Características del producto e interacción.",
    category_service_stability: "Estabilidad y velocidad",
    category_resource_cost: "Uso y costo de recursos",
    category_security_privacy_permission: "Seguridad, privacidad y permisos",
    category_other: "Otro",
    toast_recorded: "Gracias por tus comentarios",
    error_conflict: "Esta retroalimentación cambió en otros lugares; se muestra el último estado",
    error_load: "No se pudieron cargar los comentarios",
    error_generic: "No se pudieron guardar los comentarios",
    error_note_too_large: "La descripción es demasiado larga; acortarlo y enviarlo de nuevo",
};

pub const FR: FeedbackCopy = FeedbackCopy {
    action_like: "Bonne réponse",
    action_like_active: "Supprimer la note",
    action_dislike: "Mauvaise réponse",
    action_dislike_active: "Supprimer la note",
    dialog_title: "Soumettre des commentaires",
    dialog_categories: "Catégorie de commentaires",
    dialog_detail: "Détails des commentaires",
    dialog_hint: "Ajoutez des détails pour nous aider à nous améliorer. Votre soumission inclura le journal de conversation actuel.",
    category_task_result: "Résultat de la tâche",
    category_instruction_following: "Compréhension et suivi des instructions",
    category_product_interaction: "Caractéristiques du produit et interaction",
    category_service_stability: "Stabilité et vitesse",
    category_resource_cost: "Utilisation et coût des ressources",
    category_security_privacy_permission: "Sécurité, confidentialité et autorisations",
    category_other: "Autre",
    toast_recorded: "Merci pour vos commentaires",
    error_conflict: "Cette rétroaction a changé ailleurs ; le dernier état est affiché",
    error_load: "Impossible de charger les commentaires",
    error_generic: "Impossible d'enregistrer les commentaires",
    error_note_too_large: "La description est trop longue ; raccourcissez-le et soumettez-le à nouveau",
};

pub const DE: FeedbackCopy = FeedbackCopy {
    action_like: "Gute Resonanz",
    action_like_active: "Bewertung entfernen",
    action_dislike: "Schlechte Reaktion",
    action_dislike_active: "Bewertung entfernen",
    dialog_title: "Feedback abgeben",
    dialog_categories: "Feedback-Kategorie",
    dialog_detail: "Feedback-Details",
    dialog_hint: "Fügen Sie Details hinzu, um uns bei der Verbesserung zu helfen. Ihre Einreichung enthält das aktuelle Gesprächsprotokoll.",
    category_task_result: "Aufgabenergebnis",
    category_instruction_following: "Anweisungen verstehen und befolgen",
    category_product_interaction: "Produkteigenschaften und Interaktion",
    category_service_stability: "Stabilität und Geschwindigkeit",
    category_resource_cost: "Ressourcennutzung und Kosten",
    category_security_privacy_permission: "Sicherheit, Datenschutz und Berechtigungen",
    category_other: "Andere",
    toast_recorded: "Vielen Dank für Ihr Feedback",
    error_conflict: "Dieses Feedback hat sich an anderer Stelle geändert; der aktuelle Stand wird angezeigt",
    error_load: "Feedback konnte nicht geladen werden",
    error_generic: "Das Feedback konnte nicht gespeichert werden",
    error_note_too_large: "Die Beschreibung ist zu lang; kürzen Sie es und reichen Sie es erneut ein",
};

pub const RU: FeedbackCopy = FeedbackCopy {
    action_like: "Хороший ответ",
    action_like_active: "Удалить оценку",
    action_dislike: "Плохой ответ",
    action_dislike_active: "Удалить оценку",
    dialog_title: "Отправить отзыв",
    dialog_categories: "Категория обратной связи",
    dialog_detail: "Подробности обратной связи",
    dialog_hint: "Добавьте детали, чтобы помочь нам стать лучше. Ваше сообщение будет включать текущий журнал разговоров.",
    category_task_result: "Результат задачи",
    category_instruction_following: "Понимание и следование инструкциям",
    category_product_interaction: "Особенности продукта и взаимодействие",
    category_service_stability: "Стабильность и скорость",
    category_resource_cost: "Использование ресурсов и стоимость",
    category_security_privacy_permission: "Безопасность, конфиденциальность и разрешения",
    category_other: "Другое",
    toast_recorded: "Спасибо за ваш отзыв",
    error_conflict: "Этот отзыв изменился в другом месте; отображается последнее состояние",
    error_load: "Не удалось загрузить отзыв.",
    error_generic: "Не удалось сохранить отзыв",
    error_note_too_large: "Описание слишком длинное; сократите его и отправьте снова",
};

pub const PT: FeedbackCopy = FeedbackCopy {
    action_like: "Boa resposta",
    action_like_active: "Remover avaliação",
    action_dislike: "Resposta ruim",
    action_dislike_active: "Remover avaliação",
    dialog_title: "Enviar comentários",
    dialog_categories: "Categoria de comentários",
    dialog_detail: "Detalhes do feedback",
    dialog_hint: "Adicione detalhes para nos ajudar a melhorar. Seu envio incluirá o registro da conversa atual.",
    category_task_result: "Resultado da tarefa",
    category_instruction_following: "Compreensão e seguimento das instruções",
    category_product_interaction: "Recursos e interação do produto",
    category_service_stability: "Estabilidade e velocidade",
    category_resource_cost: "Uso e custo de recursos",
    category_security_privacy_permission: "Segurança, privacidade e permissões",
    category_other: "Outro",
    toast_recorded: "Obrigado pelo seu feedback",
    error_conflict: "Este feedback mudou em outro lugar; o estado mais recente é mostrado",
    error_load: "Não foi possível carregar o feedback",
    error_generic: "Não foi possível salvar o feedback",
    error_note_too_large: "A descrição é muito longa; encurte-o e envie novamente",
};

pub const fn copy_for_locale(locale: Locale) -> FeedbackCopy {
    match locale {
        Locale::Zh => ZH,
        Locale::En => EN,
        Locale::Ja => JA,
        Locale::Es => ES,
        Locale::Fr => FR,
        Locale::De => DE,
        Locale::Ru => RU,
        Locale::Pt => PT,
    }
}
