use dsh_ui_prelude::Locale;

/// Exact locale-owned `question` namespace dictionaries migrated from the browser source.
pub fn translate(locale: Locale, key: &str) -> &'static str {
    match (locale, key) {
        (Locale::Zh, "error.incomplete") => "请先完成这道问题。",
        (Locale::Zh, "error.unanswered") => "请选择一个选项或填写自定义答案。",
        (Locale::Zh, "error.unavailable") => "当前无法提交，请稍候再试。",
        (Locale::Zh, "error.resubmit") => "回答未送达，工作已继续，请再提交一次。",
        (Locale::Zh, "status.sent") => "回答已发送；面板未能关闭。",
        (Locale::Zh, "wait.takeTime") => "慢慢回答",
        (Locale::Zh, "wait.countdown") => "{seconds} 秒后继续工作",
        (Locale::Zh, "wait.paused") => "已暂停 · 剩余 {seconds} 秒",
        (Locale::Zh, "wait.held") => "会一直等你回答",
        (Locale::Zh, "wait.continued") => "已继续工作，仍可回答",
        (Locale::Zh, "review.status") => "已回答",
        (Locale::Zh, "review.skipped") => "这道问题当时被跳过。",
        (Locale::Zh, "reply.label") => "问题与回答",
        (Locale::Zh, "reply.answerLabel") => "回答：",
        (Locale::Zh, "reply.skipped") => "已跳过",
        (Locale::Zh, "nav.prev") => "上一题",
        (Locale::Zh, "nav.next") => "下一题",
        (Locale::Zh, "nav.minimize") => "收起问题卡片",
        (Locale::Zh, "nav.maximize") => "展开问题卡片",
        (Locale::Zh, "nav.cancel") => "放弃整组问题",
        (Locale::Zh, "nav.close") => "收起问题面板，可从工具调用重新打开",
        (Locale::Zh, "text.expand") => "展开",
        (Locale::Zh, "text.collapse") => "收起",
        (Locale::Zh, "option.recommended") => "推荐",
        (Locale::Zh, "custom.placeholder") => "输入你的答案",
        (Locale::Zh, "action.skip") => "跳过",
        (Locale::Zh, "action.next") => "下一题",
        (Locale::Zh, "plan.header") => "计划待审",
        (Locale::Zh, "plan.approve") => "同意执行",
        (Locale::Zh, "plan.decline") => "拒绝",
        (Locale::Zh, "plan.discuss") => "要求修改",
        (Locale::En, "error.incomplete") => "Please complete this question first.",
        (Locale::En, "error.unanswered") => "Please select an option or enter a custom answer.",
        (Locale::En, "error.unavailable") => "Cannot submit right now; try again in a moment.",
        (Locale::En, "error.resubmit") => {
            "The answer did not arrive before work continued; submit it again."
        }
        (Locale::En, "status.sent") => "Reply sent; the panel could not close.",
        (Locale::En, "wait.takeTime") => "Take time",
        (Locale::En, "wait.countdown") => "Continuing in {seconds}s",
        (Locale::En, "wait.paused") => "Paused · {seconds}s remaining",
        (Locale::En, "wait.held") => "Waiting until you answer",
        (Locale::En, "wait.continued") => "Work continued — you can still answer",
        (Locale::En, "review.status") => "Answered",
        (Locale::En, "review.skipped") => "This question was skipped.",
        (Locale::En, "reply.label") => "Questions and answers",
        (Locale::En, "reply.answerLabel") => "Answer: ",
        (Locale::En, "reply.skipped") => "Skipped",
        (Locale::En, "nav.prev") => "Previous question",
        (Locale::En, "nav.next") => "Next question",
        (Locale::En, "nav.minimize") => "Collapse the question card",
        (Locale::En, "nav.maximize") => "Expand the question card",
        (Locale::En, "nav.cancel") => "Dismiss all questions",
        (Locale::En, "nav.close") => "Close the panel — reopen it from the tool call",
        (Locale::En, "text.expand") => "Expand",
        (Locale::En, "text.collapse") => "Collapse",
        (Locale::En, "option.recommended") => "Recommended",
        (Locale::En, "custom.placeholder") => "Type your answer",
        (Locale::En, "action.skip") => "Skip",
        (Locale::En, "action.next") => "Next",
        (Locale::En, "plan.header") => "Plan review",
        (Locale::En, "plan.approve") => "Approve",
        (Locale::En, "plan.decline") => "Refuse",
        (Locale::En, "plan.discuss") => "Request changes",
        (Locale::Ja, "error.incomplete") => "先にこの質問に回答してください。",
        (Locale::Ja, "error.unanswered") => {
            "オプションを選択するか、カスタム回答を入力してください。"
        }
        (Locale::Ja, "error.unavailable") => {
            "現在送信できません。しばらくしてからもう一度お試しください。"
        }
        (Locale::Ja, "error.resubmit") => {
            "作業が続行される前に回答が届きませんでした。もう一度送信してください。"
        }
        (Locale::Ja, "status.sent") => "返信は送信されましたが、パネルを閉じられませんでした。",
        (Locale::Ja, "wait.takeTime") => "時間をかける",
        (Locale::Ja, "wait.countdown") => "{seconds}秒後に続行",
        (Locale::Ja, "wait.paused") => "一時停止中 · 残り{seconds}秒",
        (Locale::Ja, "wait.held") => "回答するまで待機中",
        (Locale::Ja, "wait.continued") => "作業は続行されました — まだ回答できます",
        (Locale::Ja, "review.status") => "回答済み",
        (Locale::Ja, "review.skipped") => "この質問はスキップされました。",
        (Locale::Ja, "reply.label") => "質問と回答",
        (Locale::Ja, "reply.answerLabel") => "回答: ",
        (Locale::Ja, "reply.skipped") => "スキップ済み",
        (Locale::Ja, "nav.prev") => "前の質問",
        (Locale::Ja, "nav.next") => "次の質問",
        (Locale::Ja, "nav.minimize") => "質問カードを折りたたむ",
        (Locale::Ja, "nav.maximize") => "質問カードを展開",
        (Locale::Ja, "nav.cancel") => "すべての質問を閉じる",
        (Locale::Ja, "nav.close") => "パネルを閉じる — ツール呼び出しから再度開けます",
        (Locale::Ja, "text.expand") => "展開",
        (Locale::Ja, "text.collapse") => "折りたたむ",
        (Locale::Ja, "option.recommended") => "推奨",
        (Locale::Ja, "custom.placeholder") => "回答を入力",
        (Locale::Ja, "action.skip") => "スキップ",
        (Locale::Ja, "action.next") => "次へ",
        (Locale::Ja, "plan.header") => "計画のレビュー",
        (Locale::Ja, "plan.approve") => "承認",
        (Locale::Ja, "plan.decline") => "拒否",
        (Locale::Ja, "plan.discuss") => "変更を依頼",
        (Locale::Es, "error.incomplete") => "Por favor complete esta pregunta primero.",
        (Locale::Es, "error.unanswered") => {
            "Seleccione una opción o ingrese una respuesta personalizada."
        }
        (Locale::Es, "error.unavailable") => {
            "No se puede enviar en este momento; Inténtalo de nuevo en un momento."
        }
        (Locale::Es, "error.resubmit") => {
            "La respuesta no llegó antes de que continuara el trabajo; enviarlo de nuevo."
        }
        (Locale::Es, "status.sent") => "Respuesta enviada; el panel no pudo cerrarse.",
        (Locale::Es, "wait.takeTime") => "tómate el tiempo",
        (Locale::Es, "wait.countdown") => "Continuando en {seconds}s",
        (Locale::Es, "wait.paused") => "En pausa · {seconds} restantes",
        (Locale::Es, "wait.held") => "Esperando hasta que respondas",
        (Locale::Es, "wait.continued") => "El trabajo continúa; aún puedes responder",
        (Locale::Es, "review.status") => "Respondido",
        (Locale::Es, "review.skipped") => "Esta pregunta fue omitida.",
        (Locale::Es, "reply.label") => "Preguntas y respuestas",
        (Locale::Es, "reply.answerLabel") => "Respuesta: ",
        (Locale::Es, "reply.skipped") => "Saltado",
        (Locale::Es, "nav.prev") => "Pregunta anterior",
        (Locale::Es, "nav.next") => "Siguiente pregunta",
        (Locale::Es, "nav.minimize") => "Contraer la tarjeta de preguntas",
        (Locale::Es, "nav.maximize") => "Ampliar la tarjeta de preguntas",
        (Locale::Es, "nav.cancel") => "Descartar todas las preguntas",
        (Locale::Es, "nav.close") => {
            "Cierre el panel; vuelva a abrirlo desde la llamada de la herramienta"
        }
        (Locale::Es, "text.expand") => "Expandir",
        (Locale::Es, "text.collapse") => "Contraer",
        (Locale::Es, "option.recommended") => "Recomendado",
        (Locale::Es, "custom.placeholder") => "Escribe tu respuesta",
        (Locale::Es, "action.skip") => "Saltar",
        (Locale::Es, "action.next") => "Siguiente",
        (Locale::Es, "plan.header") => "Revisión del plan",
        (Locale::Es, "plan.approve") => "Aprobar",
        (Locale::Es, "plan.decline") => "Rechazar",
        (Locale::Es, "plan.discuss") => "Solicitar cambios",
        (Locale::Fr, "error.incomplete") => "Veuillez d'abord répondre à cette question.",
        (Locale::Fr, "error.unanswered") => {
            "Veuillez sélectionner une option ou saisir une réponse personnalisée."
        }
        (Locale::Fr, "error.unavailable") => {
            "Impossible de soumettre pour le moment ; réessayez dans un instant."
        }
        (Locale::Fr, "error.resubmit") => {
            "La réponse n’est pas arrivée avant la poursuite des travaux ; soumettez-le à nouveau."
        }
        (Locale::Fr, "status.sent") => "Réponse envoyée ; le panneau n'a pas pu se fermer.",
        (Locale::Fr, "wait.takeTime") => "Prends le temps",
        (Locale::Fr, "wait.countdown") => "Poursuite dans {seconds} s",
        (Locale::Fr, "wait.paused") => "En pause · {seconds} restants",
        (Locale::Fr, "wait.held") => "En attente de votre réponse",
        (Locale::Fr, "wait.continued") => {
            "Le travail s'est poursuivi — vous pouvez toujours répondre"
        }
        (Locale::Fr, "review.status") => "Répondu",
        (Locale::Fr, "review.skipped") => "Cette question a été ignorée.",
        (Locale::Fr, "reply.label") => "Questions et réponses",
        (Locale::Fr, "reply.answerLabel") => "Réponse : ",
        (Locale::Fr, "reply.skipped") => "Skipped",
        (Locale::Fr, "nav.prev") => "Question précédente",
        (Locale::Fr, "nav.next") => "Question suivante",
        (Locale::Fr, "nav.minimize") => "Réduire la fiche de questions",
        (Locale::Fr, "nav.maximize") => "Développer la carte de question",
        (Locale::Fr, "nav.cancel") => "Ignorer toutes les questions",
        (Locale::Fr, "nav.close") => {
            "Fermez le panneau - rouvrez-le à partir de l'appel de l'outil"
        }
        (Locale::Fr, "text.expand") => "Développer",
        (Locale::Fr, "text.collapse") => "Réduire",
        (Locale::Fr, "option.recommended") => "Recommandé",
        (Locale::Fr, "custom.placeholder") => "Saisissez votre réponse",
        (Locale::Fr, "action.skip") => "Sauter",
        (Locale::Fr, "action.next") => "Suivant",
        (Locale::Fr, "plan.header") => "Révision des plans",
        (Locale::Fr, "plan.approve") => "Approuver",
        (Locale::Fr, "plan.decline") => "Refuser",
        (Locale::Fr, "plan.discuss") => "Demander des modifications",
        (Locale::De, "error.incomplete") => "Bitte füllen Sie zunächst diese Frage aus.",
        (Locale::De, "error.unanswered") => {
            "Bitte wählen Sie eine Option aus oder geben Sie eine benutzerdefinierte Antwort ein."
        }
        (Locale::De, "error.unavailable") => {
            "Kann momentan nicht eingereicht werden; Versuchen Sie es gleich noch einmal."
        }
        (Locale::De, "error.resubmit") => {
            "Die Antwort kam erst, als die Arbeiten weitergingen; reichen Sie es erneut ein."
        }
        (Locale::De, "status.sent") => {
            "Antwort gesendet; Das Panel konnte nicht geschlossen werden."
        }
        (Locale::De, "wait.takeTime") => "Nehmen Sie sich Zeit",
        (Locale::De, "wait.countdown") => "Fortsetzung in {seconds}s",
        (Locale::De, "wait.paused") => "Angehalten · Verbleibende {seconds}s",
        (Locale::De, "wait.held") => "Ich warte, bis du antwortest",
        (Locale::De, "wait.continued") => {
            "Die Arbeit ging weiter – Sie können immer noch antworten"
        }
        (Locale::De, "review.status") => "Beantwortet",
        (Locale::De, "review.skipped") => "Diese Frage wurde übersprungen.",
        (Locale::De, "reply.label") => "Fragen und Antworten",
        (Locale::De, "reply.answerLabel") => "Antwort: ",
        (Locale::De, "reply.skipped") => "Übersprungen",
        (Locale::De, "nav.prev") => "Vorherige Frage",
        (Locale::De, "nav.next") => "Nächste Frage",
        (Locale::De, "nav.minimize") => "Reduzieren Sie die Fragenkarte",
        (Locale::De, "nav.maximize") => "Erweitern Sie die Fragenkarte",
        (Locale::De, "nav.cancel") => "Alle Fragen ablehnen",
        (Locale::De, "nav.close") => {
            "Schließen Sie das Panel – öffnen Sie es erneut über den Tool-Aufruf"
        }
        (Locale::De, "text.expand") => "Ausklappen",
        (Locale::De, "text.collapse") => "Einklappen",
        (Locale::De, "option.recommended") => "Empfohlen",
        (Locale::De, "custom.placeholder") => "Geben Sie Ihre Antwort ein",
        (Locale::De, "action.skip") => "Überspringen",
        (Locale::De, "action.next") => "Weiter",
        (Locale::De, "plan.header") => "Planüberprüfung",
        (Locale::De, "plan.approve") => "Genehmigen",
        (Locale::De, "plan.decline") => "Ablehnen",
        (Locale::De, "plan.discuss") => "Fordern Sie Änderungen an",
        (Locale::Ru, "error.incomplete") => "Пожалуйста, сначала ответьте на этот вопрос.",
        (Locale::Ru, "error.unanswered") => {
            "Пожалуйста, выберите вариант или введите собственный ответ."
        }
        (Locale::Ru, "error.unavailable") => {
            "Невозможно отправить прямо сейчас; попробуйте еще раз через минуту."
        }
        (Locale::Ru, "error.resubmit") => {
            "Ответ не пришел до продолжения работы; отправьте его еще раз."
        }
        (Locale::Ru, "status.sent") => "Ответ отправлен; панель не могла закрыться.",
        (Locale::Ru, "wait.takeTime") => "Найдите время",
        (Locale::Ru, "wait.countdown") => "Продолжение в {seconds}s",
        (Locale::Ru, "wait.paused") => "Приостановлено · Осталось {seconds}",
        (Locale::Ru, "wait.held") => "Жду, пока ты ответишь",
        (Locale::Ru, "wait.continued") => "Работа продолжается — вы еще можете ответить",
        (Locale::Ru, "review.status") => "Ответил",
        (Locale::Ru, "review.skipped") => "Этот вопрос был пропущен.",
        (Locale::Ru, "reply.label") => "Вопросы и ответы",
        (Locale::Ru, "reply.answerLabel") => "Ответ: ",
        (Locale::Ru, "reply.skipped") => "Пропущено",
        (Locale::Ru, "nav.prev") => "Предыдущий вопрос",
        (Locale::Ru, "nav.next") => "Следующий вопрос",
        (Locale::Ru, "nav.minimize") => "Свернуть карточку с вопросом",
        (Locale::Ru, "nav.maximize") => "Развернуть карточку с вопросом",
        (Locale::Ru, "nav.cancel") => "Отклонить все вопросы",
        (Locale::Ru, "nav.close") => "Закрыть панель — открыть ее снова из вызова инструмента",
        (Locale::Ru, "text.expand") => "Развернуть",
        (Locale::Ru, "text.collapse") => "Свернуть",
        (Locale::Ru, "option.recommended") => "Рекомендуется",
        (Locale::Ru, "custom.placeholder") => "Введите ответ",
        (Locale::Ru, "action.skip") => "Пропустить",
        (Locale::Ru, "action.next") => "Далее",
        (Locale::Ru, "plan.header") => "Обзор плана",
        (Locale::Ru, "plan.approve") => "Утвердить",
        (Locale::Ru, "plan.decline") => "Отказаться",
        (Locale::Ru, "plan.discuss") => "Запросить изменения",
        (Locale::Pt, "error.incomplete") => "Por favor, responda esta pergunta primeiro.",
        (Locale::Pt, "error.unanswered") => {
            "Selecione uma opção ou insira uma resposta personalizada."
        }
        (Locale::Pt, "error.unavailable") => {
            "Não é possível enviar agora; tente novamente em um momento."
        }
        (Locale::Pt, "error.resubmit") => {
            "A resposta não chegou antes da continuação do trabalho; envie-o novamente."
        }
        (Locale::Pt, "status.sent") => "Resposta enviada; o painel não pôde fechar.",
        (Locale::Pt, "wait.takeTime") => "Reserve um tempo",
        (Locale::Pt, "wait.countdown") => "Continuando em {seconds}s",
        (Locale::Pt, "wait.paused") => "Pausado · {seconds}s restantes",
        (Locale::Pt, "wait.held") => "Esperando até você responder",
        (Locale::Pt, "wait.continued") => "O trabalho continuou – você ainda pode responder",
        (Locale::Pt, "review.status") => "Respondido",
        (Locale::Pt, "review.skipped") => "Esta questão foi ignorada.",
        (Locale::Pt, "reply.label") => "Perguntas e respostas",
        (Locale::Pt, "reply.answerLabel") => "Resposta: ",
        (Locale::Pt, "reply.skipped") => "Ignorado",
        (Locale::Pt, "nav.prev") => "Pergunta anterior",
        (Locale::Pt, "nav.next") => "Próxima pergunta",
        (Locale::Pt, "nav.minimize") => "Recolher o cartão de perguntas",
        (Locale::Pt, "nav.maximize") => "Expanda o cartão de perguntas",
        (Locale::Pt, "nav.cancel") => "Dispense todas as perguntas",
        (Locale::Pt, "nav.close") => "Feche o painel – reabra-o na chamada da ferramenta",
        (Locale::Pt, "text.expand") => "Expandir",
        (Locale::Pt, "text.collapse") => "Recolher",
        (Locale::Pt, "option.recommended") => "Recomendado",
        (Locale::Pt, "custom.placeholder") => "Digite sua resposta",
        (Locale::Pt, "action.skip") => "Pular",
        (Locale::Pt, "action.next") => "Próximo",
        (Locale::Pt, "plan.header") => "Revisão do plano",
        (Locale::Pt, "plan.approve") => "Aprovar",
        (Locale::Pt, "plan.decline") => "Recusar",
        (Locale::Pt, "plan.discuss") => "Solicitar alterações",
        (_, _) => "",
    }
}
