//! Session approval for explicit system input, shared by capable CUA providers.
//!
//! Port of `system-input.ts` and `system-input-locales.ts`. The question-asking
//! machinery is a narrow facade (`SystemInputAnswerer`) because user questions are
//! a cross-lane service; the decision state machine and error texts are exact.

use std::collections::HashMap;

use dsh_prelude::async_trait;

use super::error::NativeError;

/// Scope and interruption shown before the user grants system input.
pub struct LocalizedText {
    pub en: &'static str,
    pub zh: &'static str,
    pub ja: &'static str,
    pub es: &'static str,
    pub fr: &'static str,
    pub de: &'static str,
    pub ru: &'static str,
    pub pt: &'static str,
}

pub const SYSTEM_INPUT_QUESTION: LocalizedText = LocalizedText {
    en: "Allow the agent to control your keyboard and mouse?",
    zh: "允许智能体控制你的键盘和鼠标吗？",
    ja: "エージェントにキーボードとマウスの操作を許可しますか？",
    es: "¿Permitir que el agente controle tu teclado y ratón?",
    fr: "Autoriser l’agent à contrôler votre clavier et votre souris ?",
    de: "Darf der Agent Ihre Tastatur und Maus steuern?",
    ru: "Разрешить агенту управлять клавиатурой и мышью?",
    pt: "Permitir que o agente controle seu teclado e mouse?",
};

pub const SYSTEM_INPUT_DETAIL: LocalizedText = LocalizedText {
    en: "The agent can send system keystrokes, move your pointer, and hold or release keys and mouse buttons. This can interrupt your input. Your choice lasts until you close this session or restart DSH.",
    zh: "智能体可以发送系统键盘输入、移动指针，以及按住或松开键盘键和鼠标按钮，可能打断你的操作。此选择在关闭会话或重启 DSH 前有效。",
    ja: "エージェントはシステムへのキー入力、ポインタ移動、キーやマウスボタンの押下と解放を行えます。操作が中断される場合があります。この選択はセッションを閉じるか DSH を再起動するまで有効です。",
    es: "El agente puede enviar pulsaciones al sistema, mover el puntero y mantener pulsadas o soltar teclas y botones del ratón. Esto puede interrumpir tu interacción. Tu elección se mantiene hasta cerrar la sesión o reiniciar DSH.",
    fr: "L’agent peut envoyer des frappes au système, déplacer le pointeur et maintenir ou relâcher les touches et boutons. Cela peut interrompre vos actions. Votre choix reste valable jusqu’à la fermeture de la session ou au redémarrage de DSH.",
    de: "Der Agent kann Systemtastatureingaben senden, den Zeiger bewegen sowie Tasten und Maustasten gedrückt halten oder loslassen. Dies kann Ihre Eingabe unterbrechen. Ihre Entscheidung gilt bis zum Schließen der Sitzung oder Neustart von DSH.",
    ru: "Агент может отправлять системные нажатия клавиш, перемещать указатель, удерживать и отпускать клавиши и кнопки мыши. Это может прервать ваши действия. Выбор сохраняется до закрытия сеанса или перезапуска DSH.",
    pt: "O agente pode enviar teclas ao sistema, mover o ponteiro e manter teclas e botões pressionados ou soltá-los. Isso pode interromper sua interação. Sua escolha vale até encerrar a sessão ou reiniciar o DSH.",
};

/// applicationAccessDisplay.approve copy; the approval label approved access in the
/// shared application-access dialog. Kept in sync with `locales.ts`.
pub const APPLICATION_ACCESS_APPROVE: LocalizedText = LocalizedText {
    en: "Allow for this session",
    zh: "本会话允许",
    ja: "このセッションで許可",
    es: "Permitir durante esta sesión",
    fr: "Autoriser pour cette session",
    de: "Für diese Sitzung zulassen",
    ru: "Разрешить для этого сеанса",
    pt: "Permitir nesta sessão",
};

pub const SYSTEM_INPUT_REJECT_LABEL: &str = "Deny";
pub const SYSTEM_INPUT_QUESTION_ID: &str = "cua-system-input";

/// Answer to the system-input question: which label was selected, plus any custom text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemInputAnswer {
    pub id: String,
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

/// Whether asking was cancelled by the human (`ASK_CANCELLED`) or failed otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskFailure {
    Cancelled,
    Other(String),
}

/// Cross-lane facade for the `userQuestions` service: ask the approval question and
/// report the answer shape used by the approval decision.
#[async_trait]
pub trait SystemInputAnswerer: Send {
    async fn ask(&mut self) -> Result<Vec<SystemInputAnswer>, AskFailure>;
}

/// The per-call route and any approval required before dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemInputResolution {
    /// No system input; use the provider default route.
    WindowDirected,
    /// System input may dispatch immediately.
    Granted,
    /// System input requires this approval to succeed first.
    RequiresApproval,
}

enum Decision {
    Granted,
    Denied,
    Asking,
}

/// Access is scoped to the live Session and never grants application access.
pub struct SystemInputControl<A: SystemInputAnswerer> {
    decisions: HashMap<String, Decision>,
    require_approval: bool,
    answerer: Option<A>,
}

impl<A: SystemInputAnswerer> SystemInputControl<A> {
    pub fn new(require_approval: bool, answerer: Option<A>) -> Self {
        Self {
            decisions: HashMap::new(),
            require_approval,
            answerer,
        }
    }

    /// Select the per-call route and any approval required before dispatch.
    /// @param agent - stable Agent/session key.
    /// @param agent_is_subagent - session origin check for delegated tasks.
    /// @param requested - whether the caller explicitly requested system input.
    pub fn resolve(
        &self,
        agent: &str,
        agent_is_subagent: bool,
        requested: bool,
    ) -> Result<SystemInputResolution, NativeError> {
        if !requested {
            return Ok(SystemInputResolution::WindowDirected);
        }
        if agent_is_subagent {
            return Err(NativeError::new(
                "SYSTEM_INPUT_UNAVAILABLE",
                "Delegated tasks cannot control the system keyboard or mouse. Use a window-directed action or report the required system input to the main task.",
            ));
        }
        if !self.require_approval || matches!(self.decisions.get(agent), Some(Decision::Granted)) {
            return Ok(SystemInputResolution::Granted);
        }
        Ok(SystemInputResolution::RequiresApproval)
    }

    /// Run the approval step; a granted decision is remembered for the session.
    pub async fn approve(&mut self, agent: &str) -> Result<(), NativeError> {
        match self.decisions.get(agent) {
            Some(Decision::Asking) => {
                return Err(NativeError::new(
                    "SYSTEM_INPUT_PENDING",
                    "Wait for the outstanding system input request",
                ));
            }
            Some(Decision::Granted) => return Ok(()),
            Some(Decision::Denied) => {
                return Err(NativeError::new(
                    "SYSTEM_INPUT_DENIED",
                    "The user declined system input for this session. No input was sent. Use non-system actions.",
                ));
            }
            None => {}
        }
        if self.answerer.is_none() {
            return Err(NativeError::new(
                "SYSTEM_INPUT_APPROVAL_UNAVAILABLE",
                "No human answerer is available for system input",
            ));
        }
        self.decisions.insert(agent.to_owned(), Decision::Asking);
        let approve = APPLICATION_ACCESS_APPROVE.en;
        let result = self.answerer.as_mut().unwrap().ask().await;
        match result {
            Ok(answers) => {
                let granted = answers.len() == 1
                    && answers[0].id == SYSTEM_INPUT_QUESTION_ID
                    && !answers[0]
                        .custom
                        .as_deref()
                        .is_some_and(|text| !text.trim().is_empty())
                    && answers[0].selected.len() == 1
                    && answers[0].selected[0] == approve;
                self.decisions.insert(
                    agent.to_owned(),
                    if granted {
                        Decision::Granted
                    } else {
                        Decision::Denied
                    },
                );
                if granted {
                    Ok(())
                } else {
                    Err(NativeError::new(
                        "SYSTEM_INPUT_DENIED",
                        "The user declined system input for this session. No input was sent. Use non-system actions.",
                    ))
                }
            }
            Err(failure) => {
                self.decisions.remove(agent);
                match failure {
                    AskFailure::Cancelled => Err(NativeError::new(
                        "SYSTEM_INPUT_APPROVAL_CANCELLED",
                        "The system input request was dismissed. Continue without system input unless the user asks to reconsider",
                    )),
                    AskFailure::Other(message) => {
                        Err(NativeError::new("SYSTEM_INPUT_ASK_FAILED", message))
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedAnswerer {
        answers: Vec<SystemInputAnswer>,
    }
    #[async_trait]
    impl SystemInputAnswerer for FixedAnswerer {
        async fn ask(&mut self) -> Result<Vec<SystemInputAnswer>, AskFailure> {
            Ok(self.answers.clone())
        }
    }

    fn approving() -> FixedAnswerer {
        FixedAnswerer {
            answers: vec![SystemInputAnswer {
                id: SYSTEM_INPUT_QUESTION_ID.into(),
                selected: vec!["Allow for this session".into()],
                custom: None,
            }],
        }
    }

    #[test]
    fn unrequested_input_never_asks() {
        let control = SystemInputControl::new(true, Some(approving()));
        assert!(matches!(
            control.resolve("a", false, false),
            Ok(SystemInputResolution::WindowDirected)
        ));
    }

    #[test]
    fn subagents_cannot_control_system_input() {
        let control = SystemInputControl::new(false, None::<FixedAnswerer>);
        let error = control.resolve("a", true, true).unwrap_err();
        assert_eq!(error.code, "SYSTEM_INPUT_UNAVAILABLE");
    }

    #[tokio::test]
    async fn approval_is_remembered_for_the_session() {
        let mut control = SystemInputControl::new(true, Some(approving()));
        assert!(matches!(
            control.resolve("a", false, true),
            Ok(SystemInputResolution::RequiresApproval)
        ));
        control.approve("a").await.unwrap();
        assert!(matches!(
            control.resolve("a", false, true),
            Ok(SystemInputResolution::Granted)
        ));
    }

    #[tokio::test]
    async fn denial_is_remembered_and_reports_exact_text() {
        let answerer = FixedAnswerer {
            answers: vec![SystemInputAnswer {
                id: SYSTEM_INPUT_QUESTION_ID.into(),
                selected: vec!["Deny".into()],
                custom: None,
            }],
        };
        let mut control = SystemInputControl::new(true, Some(answerer));
        let error = control.approve("a").await.unwrap_err();
        assert_eq!(error.code, "SYSTEM_INPUT_DENIED");
        assert_eq!(
            error.message,
            "The user declined system input for this session. No input was sent. Use non-system actions."
        );
    }

    #[tokio::test]
    async fn cancellation_clears_the_decision() {
        struct Cancelling;
        #[async_trait]
        impl SystemInputAnswerer for Cancelling {
            async fn ask(&mut self) -> Result<Vec<SystemInputAnswer>, AskFailure> {
                Err(AskFailure::Cancelled)
            }
        }
        let mut control = SystemInputControl::new(true, Some(Cancelling));
        let error = control.approve("a").await.unwrap_err();
        assert_eq!(error.code, "SYSTEM_INPUT_APPROVAL_CANCELLED");
        assert!(matches!(
            control.resolve("a", false, true),
            Ok(SystemInputResolution::RequiresApproval)
        ));
    }

    #[tokio::test]
    async fn missing_answerer_fails_loud() {
        let mut control = SystemInputControl::new(true, None::<FixedAnswerer>);
        let error = control.approve("a").await.unwrap_err();
        assert_eq!(error.code, "SYSTEM_INPUT_APPROVAL_UNAVAILABLE");
    }
}
