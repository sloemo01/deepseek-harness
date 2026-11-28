//! `ScriptRealmError` mirror and type-erased failure causes.
//!
//! The TypeScript `cause` channel carries arbitrary thrown values. Native Rust
//! represents them as type-erased error objects; string causes thrown by a
//! host are wrapped so `message` equality is preserved.

use std::{error::Error as StdError, fmt, rc::Rc};

use super::ScriptRealmId;

/// Realm operation that failed, mirroring the TypeScript stage union.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Create,
    Expose,
    Execute,
    Dispose,
}

impl Stage {
    /// Exact discriminator spelling of the TypeScript stage string.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Create => "create",
            Stage::Expose => "expose",
            Stage::Execute => "execute",
            Stage::Dispose => "dispose",
        }
    }
}

/// Error wrapper for a bare string thrown across the platform boundary.
#[derive(Debug)]
struct StringError(String);

impl fmt::Display for StringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl StdError for StringError {}

/// Type-erased thrown value preserving the JavaScript `unknown` cause channel.
#[derive(Clone)]
pub struct Cause(Rc<dyn StdError>);

impl Cause {
    /// Wrap a host error object.
    pub fn new(error: impl StdError + 'static) -> Self {
        Self(Rc::new(error))
    }

    /// Wrap an already type-erased host error object.
    pub fn from_rc(error: Rc<dyn StdError>) -> Self {
        Self(error)
    }

    /// Represent a bare thrown string, matching JavaScript message identity.
    pub fn message(text: impl Into<String>) -> Self {
        Self(Rc::new(StringError(text.into())))
    }

    /// The thrown value's message, matching JavaScript `error.message`.
    pub fn text(&self) -> String {
        self.0.to_string()
    }
}

impl fmt::Debug for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cause({})", self.0)
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// Failure of one execution-environment operation, mirroring `ScriptRealmError`.
///
/// The equality-relevant payload is `stage`, `realmId`, optional `url`,
/// `message`, and the chained `cause`, exactly as TypeScript consumers match
/// with `rejects.toMatchObject`.
#[derive(Clone)]
pub struct ScriptRealmError {
    /// Realm operation that failed.
    pub stage: Stage,
    /// Environment in which the operation failed.
    pub realm_id: ScriptRealmId,
    /// Requested script URL when the failure concerns script execution.
    pub url: Option<String>,
    /// Human-readable message, exactly as composed by the throwing operation.
    pub message: String,
    /// Underlying thrown value when one exists.
    pub cause: Option<Cause>,
}

impl ScriptRealmError {
    /// Construct one failure with the exact TypeScript field semantics: the
    /// `url` member is absent unless supplied.
    pub fn new(
        stage: Stage,
        realm_id: ScriptRealmId,
        message: impl Into<String>,
        url: Option<String>,
        cause: Option<Cause>,
    ) -> Self {
        Self {
            stage,
            realm_id,
            url,
            message: message.into(),
            cause,
        }
    }
}

impl fmt::Debug for ScriptRealmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptRealmError")
            .field("stage", &self.stage)
            .field("realm_id", &self.realm_id)
            .field("url", &self.url)
            .field("message", &self.message)
            .field("cause", &self.cause)
            .finish()
    }
}

impl fmt::Display for ScriptRealmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl StdError for ScriptRealmError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_causes_preserve_their_message() {
        let cause = Cause::message("script execution failed");
        assert_eq!(cause.text(), "script execution failed");
    }

    #[test]
    fn stage_spelling_matches_the_typescript_discriminator() {
        assert_eq!(Stage::Create.as_str(), "create");
        assert_eq!(Stage::Dispose.as_str(), "dispose");
    }
}
