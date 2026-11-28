//! Native client state and upload protocol for the DeepSeek archive importer.
//! The GPUI dialog renderer consumes this state; the parser is transport-agnostic
//! and handles every partial NDJSON byte boundary deterministically.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum UploadProgress {
    Uploading { fraction: f64 },
    Reading,
    Importing { done: u64, total: u64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedSession {
    pub workspace_id: String,
    pub session_id: String,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ImportOutcome {
    Imported { sessions: Vec<ImportedSession> },
    Failed { message: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ImportLine {
    Progress { done: u64, total: u64 },
    Outcome { outcome: ImportOutcome },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogPhase {
    Editing,
    Running,
    Done,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImportError {
    InvalidJson,
    MissingResult,
    Cancelled,
    ConnectionFailed,
}

impl ImportError {
    pub const fn text(self) -> &'static str {
        match self {
            Self::InvalidJson => "the server answered with invalid JSON",
            Self::MissingResult => "the server ended the answer without a result",
            Self::Cancelled => "the upload was cancelled",
            Self::ConnectionFailed => "the upload connection failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportDialogState {
    pub phase: DialogPhase,
    pub archive_name: Option<String>,
    pub workspace_id: Option<String>,
    pub progress: Option<UploadProgress>,
    pub outcome: Option<Result<ImportOutcome, ImportError>>,
}

impl Default for ImportDialogState {
    fn default() -> Self {
        Self {
            phase: DialogPhase::Editing,
            archive_name: None,
            workspace_id: None,
            progress: None,
            outcome: None,
        }
    }
}

impl ImportDialogState {
    pub fn begin(&mut self, archive_name: impl Into<String>, workspace_id: Option<String>) {
        self.phase = DialogPhase::Running;
        self.archive_name = Some(archive_name.into());
        self.workspace_id = workspace_id;
        self.progress = Some(UploadProgress::Uploading { fraction: 0.0 });
        self.outcome = None;
    }
    pub fn finish(&mut self, outcome: Result<ImportOutcome, ImportError>) {
        self.phase = DialogPhase::Done;
        self.outcome = Some(outcome);
    }
}

/// Incremental `application/x-ndjson` answer parser. Progress lines may repeat;
/// exactly one outcome line settles the transfer. An invalid first line settles
/// the answer immediately, just as the browser transport does.
#[derive(Default)]
pub struct NdjsonAnswerParser {
    buffer: String,
    pub progress: Option<UploadProgress>,
    pub outcome: Option<Result<ImportOutcome, ImportError>>,
}

impl NdjsonAnswerParser {
    pub fn push_bytes(&mut self, bytes: &[u8]) {
        self.buffer.push_str(&String::from_utf8_lossy(bytes));
        while let Some(index) = self.buffer.find('\n') {
            let line = self.buffer[..index].trim_end_matches('\r').to_owned();
            self.buffer.drain(..=index);
            self.push_line(&line);
        }
    }
    pub fn push_line(&mut self, line: &str) {
        if line.trim().is_empty() || self.outcome.is_some() {
            return;
        }
        match dsh_prelude::serde_json::from_str::<ImportLine>(line) {
            Ok(ImportLine::Progress { done, total }) => {
                self.progress = Some(UploadProgress::Importing { done, total })
            }
            Ok(ImportLine::Outcome { outcome }) => self.outcome = Some(Ok(outcome)),
            Err(_) => self.outcome = Some(Err(ImportError::InvalidJson)),
        }
    }
    /// Final unterminated content is a line. No outcome means the server ended early.
    pub fn finish(&mut self) {
        let rest = std::mem::take(&mut self.buffer);
        if !rest.trim().is_empty() {
            self.push_line(rest.trim());
        }
        if self.outcome.is_none() {
            self.outcome = Some(Err(ImportError::MissingResult));
        }
    }
}

/// Locale-owned exact copy. Values intentionally live in the feature crate rather
/// than being hardcoded in generic controls.
pub struct Copy {
    pub action: &'static str,
    pub title: &'static str,
    pub choose: &'static str,
    pub importing: &'static str,
    pub done: &'static str,
    pub failed: &'static str,
    pub cancel: &'static str,
    pub close: &'static str,
}

pub fn copy(language: &str) -> Copy {
    match language.split(['-', '_']).next().unwrap_or("en") {
        "zh" => Copy {
            action: "导入 DeepSeek 聊天",
            title: "导入 DeepSeek 聊天",
            choose: "选择导出 ZIP",
            importing: "正在导入",
            done: "导入完成",
            failed: "导入失败",
            cancel: "取消",
            close: "关闭",
        },
        "ja" => Copy {
            action: "DeepSeek チャットをインポート",
            title: "DeepSeek チャットをインポート",
            choose: "エクスポート ZIP を選択",
            importing: "インポート中",
            done: "インポート完了",
            failed: "インポート失敗",
            cancel: "キャンセル",
            close: "閉じる",
        },
        "es" => Copy {
            action: "Importar chats de DeepSeek",
            title: "Importar chats de DeepSeek",
            choose: "Elegir ZIP exportado",
            importing: "Importando",
            done: "Importación completada",
            failed: "Error de importación",
            cancel: "Cancelar",
            close: "Cerrar",
        },
        "fr" => Copy {
            action: "Importer les chats DeepSeek",
            title: "Importer les chats DeepSeek",
            choose: "Choisir le ZIP exporté",
            importing: "Importation",
            done: "Importation terminée",
            failed: "Échec de l’importation",
            cancel: "Annuler",
            close: "Fermer",
        },
        "de" => Copy {
            action: "DeepSeek-Chats importieren",
            title: "DeepSeek-Chats importieren",
            choose: "Export-ZIP auswählen",
            importing: "Import läuft",
            done: "Import abgeschlossen",
            failed: "Import fehlgeschlagen",
            cancel: "Abbrechen",
            close: "Schließen",
        },
        "ru" => Copy {
            action: "Импортировать чаты DeepSeek",
            title: "Импортировать чаты DeepSeek",
            choose: "Выбрать ZIP экспорта",
            importing: "Импорт",
            done: "Импорт завершён",
            failed: "Ошибка импорта",
            cancel: "Отмена",
            close: "Закрыть",
        },
        "pt" => Copy {
            action: "Importar chats do DeepSeek",
            title: "Importar chats do DeepSeek",
            choose: "Escolher ZIP exportado",
            importing: "Importando",
            done: "Importação concluída",
            failed: "Falha na importação",
            cancel: "Cancelar",
            close: "Fechar",
        },
        _ => Copy {
            action: "Import DeepSeek chats",
            title: "Import DeepSeek chats",
            choose: "Choose export ZIP",
            importing: "Importing",
            done: "Import complete",
            failed: "Import failed",
            cancel: "Cancel",
            close: "Close",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_handles_split_progress_and_outcome() {
        let mut parser = NdjsonAnswerParser::default();
        parser.push_bytes(br#"{"type":"progress","done":1"#);
        parser.push_bytes(
            br#", "total":2}
{"type":"outcome","outcome":{"type":"failed","message":"bad"}}
"#,
        );
        assert_eq!(
            parser.progress,
            Some(UploadProgress::Importing { done: 1, total: 2 })
        );
        assert!(matches!(
            parser.outcome,
            Some(Ok(ImportOutcome::Failed { .. }))
        ));
    }

    #[test]
    fn eof_without_result_is_missing_result() {
        let mut parser = NdjsonAnswerParser::default();
        parser.push_line(r#"{"type":"progress","done":1,"total":2}"#);
        parser.finish();
        assert_eq!(parser.outcome, Some(Err(ImportError::MissingResult)));
    }
}
