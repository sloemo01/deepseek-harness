//! GPUI queue editing and steering controls.
//!
//! The entity is intentionally thin: it renders the bounded queue projection,
//! owns component-local edit/busy/collapsed state, and delegates each mutation
//! to the session adapter callback. Durable inbox events remain authoritative.

use std::rc::Rc;

use dsh_client_ui_primitives::units::u131a::inline_editor::InlineEditor;
use dsh_ui_prelude::gpui::{
    AnyElement, App, Context, Entity, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use super::queue::{PendingQueueProjection, QueueAction, QueuedMessage};

/// Locale-owned queue-control copy, migrated verbatim from the browser dictionaries.
#[derive(Clone, Copy, Debug)]
pub struct QueueCopy {
    pub count_template: &'static str,
    pub sending: &'static str,
    pub image: &'static str,
    pub edit: &'static str,
    pub edit_unsupported: &'static str,
    pub save: &'static str,
    pub cancel_edit: &'static str,
    pub remove: &'static str,
    pub steer: &'static str,
    pub steer_unavailable: &'static str,
    pub edit_failed: &'static str,
    pub remove_failed: &'static str,
    pub steer_failed: &'static str,
}

impl QueueCopy {
    pub fn count(&self, n: usize) -> String {
        self.count_template.replace("{n}", &n.to_string())
    }
}

macro_rules! queue_copy {
    ($count:expr, $sending:expr, $image:expr, $edit:expr, $unsupported:expr, $save:expr, $cancel:expr, $remove:expr, $steer:expr, $unavailable:expr, $edit_failed:expr, $remove_failed:expr, $steer_failed:expr) => {
        QueueCopy {
            count_template: $count,
            sending: $sending,
            image: $image,
            edit: $edit,
            edit_unsupported: $unsupported,
            save: $save,
            cancel_edit: $cancel,
            remove: $remove,
            steer: $steer,
            steer_unavailable: $unavailable,
            edit_failed: $edit_failed,
            remove_failed: $remove_failed,
            steer_failed: $steer_failed,
        }
    };
}

pub const QUEUE_ZH: QueueCopy = queue_copy!(
    "{n} 条排队消息",
    "发送中…",
    "排队消息图片",
    "编辑排队消息",
    "包含非文本内容，暂不支持编辑",
    "保存排队消息",
    "取消编辑",
    "删除排队消息",
    "插话发送",
    "仅运行中可插话发送",
    "编辑失败：这条消息可能已经开始发送。",
    "删除失败：这条消息可能已经开始发送。",
    "插话发送失败，请重试。"
);
pub const QUEUE_EN: QueueCopy = queue_copy!(
    "{n} queued messages",
    "Sending…",
    "Queued message image",
    "Edit queued message",
    "Contains non-text content; editing is not supported yet",
    "Save queued message",
    "Cancel editing",
    "Remove queued message",
    "Steer queued message",
    "Steering is available only while the agent is running",
    "Edit failed: this message may have already started sending.",
    "Removal failed: this message may have already started sending.",
    "Steering failed. Try again."
);
pub const QUEUE_JA: QueueCopy = queue_copy!(
    "{n}件のキュー済みメッセージ",
    "送信中…",
    "キュー済みメッセージの画像",
    "キュー済みメッセージを編集",
    "テキスト以外の内容を含むため、まだ編集できません",
    "キュー済みメッセージを保存",
    "編集をキャンセル",
    "キュー済みメッセージを削除",
    "キュー内のメッセージを実行中の指示に追加",
    "指示の変更はエージェントの実行中のみ利用できます",
    "編集に失敗しました。このメッセージはすでに送信が開始されている可能性があります。",
    "削除に失敗しました。このメッセージはすでに送信が開始されている可能性があります。",
    "指示の変更に失敗しました。再試行してください。"
);
pub const QUEUE_ES: QueueCopy = queue_copy!(
    "Mensajes en cola {n}",
    "Enviando…",
    "Imagen de mensaje en cola",
    "Editar mensaje en cola",
    "Contiene contenido que no es texto; la edición aún no es compatible",
    "Guardar mensaje en cola",
    "Cancelar edición",
    "Eliminar mensaje en cola",
    "Redirigir mensaje en cola",
    "La dirección solo está disponible mientras el agente está en ejecución",
    "Error de edición: es posible que este mensaje ya haya comenzado a enviarse.",
    "Error al eliminar: es posible que este mensaje ya haya comenzado a enviarse.",
    "La dirección falló. Intentar otra vez."
);
pub const QUEUE_FR: QueueCopy = queue_copy!(
    "Messages en file d'attente {n}",
    "Envoi…",
    "Image du message en file d'attente",
    "Modifier le message en file d'attente",
    "Contient du contenu non textuel ; l'édition n'est pas encore prise en charge",
    "Enregistrer le message en file d'attente",
    "Annuler la modification",
    "Supprimer le message en file d'attente",
    "Guider avec le message en attente",
    "Le pilotage est disponible uniquement lorsque l'agent est en cours d'exécution",
    "Échec de la modification : l'envoi de ce message a peut-être déjà commencé.",
    "Échec de la suppression : l'envoi de ce message a peut-être déjà commencé.",
    "La direction a échoué. Essayer à nouveau."
);
pub const QUEUE_DE: QueueCopy = queue_copy!(
    "{n} Nachrichten in der Warteschlange",
    "Senden…",
    "Nachrichtenbild in der Warteschlange",
    "Bearbeiten Sie die Nachricht in der Warteschlange",
    "Enthält Nicht-Textinhalte; Bearbeitung wird noch nicht unterstützt",
    "Speichern Sie die Nachricht in der Warteschlange",
    "Bearbeitung abbrechen",
    "Entfernen Sie die Nachricht in der Warteschlange",
    "Mit vorgemerkter Nachricht lenken",
    "Die Steuerung ist nur verfügbar, während der Agent ausgeführt wird",
    "Bearbeitung fehlgeschlagen: Der Versand dieser Nachricht wurde möglicherweise bereits gestartet.",
    "Fehler beim Entfernen: Der Versand dieser Nachricht wurde möglicherweise bereits gestartet.",
    "Lenkung versagt. Versuchen Sie es erneut."
);
pub const QUEUE_RU: QueueCopy = queue_copy!(
    "Сообщения в очереди {n}",
    "Отправка…",
    "Изображение сообщения в очереди",
    "Изменить сообщение в очереди",
    "Содержит нетекстовый контент; редактирование пока не поддерживается",
    "Сохранить сообщение в очереди",
    "Отменить редактирование",
    "Удалить сообщение из очереди",
    "Направить сообщение из очереди",
    "Управление доступно только во время работы агента.",
    "Не удалось изменить: возможно, это сообщение уже начало отправляться.",
    "Удаление не удалось: возможно, это сообщение уже начало отправляться.",
    "Рулевое управление не удалось. Попробуйте еще раз."
);
pub const QUEUE_PT: QueueCopy = queue_copy!(
    "{n} mensagens na fila",
    "Enviando…",
    "Imagem de mensagem na fila",
    "Editar mensagem na fila",
    "Contém conteúdo não textual; a edição ainda não é suportada",
    "Salvar mensagem na fila",
    "Cancelar edição",
    "Remover mensagem na fila",
    "Orientar com mensagem da fila",
    "A direção está disponível apenas enquanto o agente está em execução",
    "Falha na edição: esta mensagem pode já ter começado a ser enviada.",
    "Falha na remoção: esta mensagem pode já ter começado a ser enviada.",
    "A direção falhou. Tente novamente."
);

pub fn queue_copy_for_locale(locale: Locale) -> QueueCopy {
    match locale {
        Locale::Zh => QUEUE_ZH,
        Locale::En => QUEUE_EN,
        Locale::Ja => QUEUE_JA,
        Locale::Es => QUEUE_ES,
        Locale::Fr => QUEUE_FR,
        Locale::De => QUEUE_DE,
        Locale::Ru => QUEUE_RU,
        Locale::Pt => QUEUE_PT,
    }
}

/// Session-adapter mutation callback. The adapter performs remote validation,
/// updates busy/error presentation, and awaits the authoritative inbox splice.
pub type QueueMutationCallback = Rc<dyn Fn(String, QueueAction, &mut Window, &mut App)>;

/// GPUI queue strip. Its memory use is bounded by `PendingQueueProjection` plus
/// at most one inline editor entity; rows outside the budget are dropped before render.
pub struct QueueDockEntity {
    pub queue: PendingQueueProjection,
    pub running: bool,
    pub mutable: bool,
    pub collapsed: bool,
    pub busy: Option<String>,
    pub editing: Option<String>,
    editor: Option<Entity<InlineEditor>>,
    on_action: QueueMutationCallback,
    locale: Locale,
}

impl QueueDockEntity {
    pub fn new(
        queue: PendingQueueProjection,
        on_action: QueueMutationCallback,
        locale: Locale,
    ) -> Self {
        Self {
            queue,
            running: false,
            mutable: true,
            collapsed: true,
            busy: None,
            editing: None,
            editor: None,
            on_action,
            locale,
        }
    }

    pub fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    pub fn set_mutable(&mut self, mutable: bool) {
        self.mutable = mutable;
        if !mutable {
            self.editing = None;
            self.editor = None;
        }
    }

    pub fn set_busy(&mut self, item_id: Option<String>) {
        self.busy = item_id;
    }

    fn begin_edit(&mut self, row: &QueuedMessage, window: &mut Window, cx: &mut Context<Self>) {
        if row.content.iter().any(|block| block.as_text().is_none()) {
            return;
        }
        let id = row.id.clone();
        let text = row.text();
        let locale = self.locale;
        let weak_save = cx.weak_entity();
        let weak_cancel = cx.weak_entity();
        let editor = cx.new(|cx| {
            InlineEditor::new(
                &text,
                queue_copy_for_locale(locale).edit,
                Rc::new(|_, _, _| {}),
                Rc::new(move |window, cx| {
                    let _ = weak_save.update(cx, |this, cx| this.save_edit(window, cx));
                }),
                Rc::new(move |_, cx| {
                    let _ = weak_cancel.update(cx, |this, cx| this.cancel_edit(cx));
                }),
                window,
                cx,
            )
        });
        self.editing = Some(id);
        self.editor = Some(editor);
    }

    fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.clone() else {
            return;
        };
        let Some(editor) = &self.editor else { return };
        let text = editor.read(cx).value(cx);
        if text.trim().is_empty() || self.busy.is_some() {
            return;
        }
        self.busy = Some(id.clone());
        (self.on_action.clone())(
            id,
            QueueAction::Edit {
                content: vec![crate::units::u115a::model::ContentBlock::text(text)],
            },
            window,
            cx,
        );
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.editing = None;
            self.editor = None;
            cx.notify();
        }
    }

    fn mutate(
        &mut self,
        id: String,
        action: QueueAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(id.clone());
        (self.on_action.clone())(id, action, window, cx);
    }

    fn action_button(
        &mut self,
        id: String,
        label: &'static str,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut button = div()
            .id(SharedString::from(format!("{id}-{label}")))
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(if enabled {
                cx.theme().palette.alias_label_secondary
            } else {
                cx.theme().palette.alias_label_tertiary
            });
        if enabled {
            button = button
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)));
        }
        button.child(label).into_any_element()
    }
}

impl Render for QueueDockEntity {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = queue_copy_for_locale(self.locale);
        self.queue.enforce_memory_budget();
        let rows = self.queue.next_turn.clone();
        let row_count = rows.len();
        if row_count == 0 {
            return div().into_any_element();
        }
        let interaction_active = self.editing.is_some() || self.busy.is_some();
        let expanded = !self.collapsed || interaction_active;
        let list_visible = row_count == 1 || expanded;
        let palette = cx.theme().palette;
        let mut root = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .rounded(px(8.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l4)
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary);
        if row_count > 1 {
            let label = copy.count(row_count);
            let chevron = if expanded { "⌄" } else { "⌃" };
            let mut header = div()
                .id("queue-header")
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.0))
                .text_size(px(12.0))
                .child(label)
                .child(chevron);
            if !interaction_active {
                header = header
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.collapsed = !this.collapsed;
                        cx.notify();
                    }));
            }
            root = root.child(header);
        }
        if list_visible {
            let mut list = div().flex().flex_col().w_full();
            for row in rows {
                let text = row.text();
                let text_only = row.content.iter().all(|block| block.as_text().is_some());
                let editing = self.editing.as_deref() == Some(row.id.as_str());
                let mut line = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .min_w_0();
                if editing {
                    if let Some(editor) = &self.editor {
                        line = line.child(div().flex_1().min_w_0().child(editor.clone()));
                    }
                } else {
                    line = line.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .child(text),
                    );
                }
                if self.mutable {
                    let mut actions = div().flex().items_center().gap(px(2.0));
                    if editing {
                        actions = actions.child(self.action_button(
                            format!("{}-save", row.id),
                            copy.save,
                            |this, window, cx| this.save_edit(window, cx),
                            self.busy.is_none(),
                            cx,
                        ));
                        actions = actions.child(self.action_button(
                            format!("{}-cancel", row.id),
                            copy.cancel_edit,
                            |this, _, cx| this.cancel_edit(cx),
                            self.busy.is_none(),
                            cx,
                        ));
                    } else {
                        let edit_id = row.id.clone();
                        let edit_row = row.clone();
                        actions = actions.child(self.action_button(
                            format!("{}-edit", row.id),
                            copy.edit,
                            move |this, window, cx| {
                                let row = edit_row.clone();
                                this.begin_edit(&row, window, cx)
                            },
                            self.busy.is_none() && text_only,
                            cx,
                        ));
                        actions = actions.child(self.action_button(
                            format!("{}-remove", row.id),
                            copy.remove,
                            move |this, window, cx| {
                                this.mutate(edit_id.clone(), QueueAction::Remove, window, cx)
                            },
                            self.busy.is_none(),
                            cx,
                        ));
                        let steer_id = row.id.clone();
                        actions = actions.child(self.action_button(
                            format!("{}-steer", row.id),
                            copy.steer,
                            move |this, window, cx| {
                                this.mutate(steer_id.clone(), QueueAction::Steer, window, cx)
                            },
                            self.busy.is_none() && self.running,
                            cx,
                        ));
                    }
                    line = line.child(actions);
                }
                list = list.child(line);
            }
            root = root.child(list);
        }
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_locale_owned_for_every_locale() {
        for locale in [
            Locale::Zh,
            Locale::En,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            let copy = queue_copy_for_locale(locale);
            assert!(!copy.edit.is_empty());
            assert!(!copy.steer_unavailable.is_empty());
        }
        assert_eq!(
            queue_copy_for_locale(Locale::En).count(2),
            "2 queued messages"
        );
    }
}
