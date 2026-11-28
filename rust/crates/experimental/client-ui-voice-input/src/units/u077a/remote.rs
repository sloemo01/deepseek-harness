//! Narrow Remote facade used by mounted voice UI actions.

use dsh_prelude::async_trait;

use crate::units::u077a::abort::VoiceAbortSignal;
use crate::units::u077a::types::{
    RemoteResult, SpeechPreparationOptions, SpeechProviderId, SpeechSelectionPatch, Transcript,
    TranscriptionRequest,
};

/// Generated speech Remote transport. Error identity remains transport-owned;
/// the UI action layer only decides whether command-style calls unwrap it.
#[async_trait]
pub trait SpeechRemoteTransport: Send + Sync {
    type Error: Send;

    async fn transcribe(
        &self,
        request: TranscriptionRequest,
        signal: VoiceAbortSignal,
    ) -> RemoteResult<Transcript, Self::Error>;
    async fn configure(&self, patch: SpeechSelectionPatch) -> RemoteResult<(), Self::Error>;
    async fn prepare(
        &self,
        provider_id: SpeechProviderId,
        options: Option<SpeechPreparationOptions>,
    ) -> RemoteResult<(), Self::Error>;
    async fn cancel_preparation(
        &self,
        provider_id: SpeechProviderId,
    ) -> RemoteResult<(), Self::Error>;
}

/// Injected action implementation created by `mountVoiceInput`. Transcription
/// intentionally returns the raw Remote carrier because `VoiceInput` renders
/// service failure text inline, while configuration and preparation commands
/// throw/reject failed results exactly like the TypeScript actions.
pub struct VoiceRemoteActions<R> {
    remote: R,
}

impl<R> VoiceRemoteActions<R> {
    pub const fn new(remote: R) -> Self {
        Self { remote }
    }
    pub const fn remote(&self) -> &R {
        &self.remote
    }
}

impl<R: SpeechRemoteTransport> VoiceRemoteActions<R> {
    pub async fn transcribe(
        &self,
        request: TranscriptionRequest,
        signal: VoiceAbortSignal,
    ) -> RemoteResult<Transcript, R::Error> {
        self.remote.transcribe(request, signal).await
    }
    pub async fn configure(&self, patch: SpeechSelectionPatch) -> Result<(), R::Error> {
        match self.remote.configure(patch).await {
            RemoteResult::Ok(()) => Ok(()),
            RemoteResult::Err(error) => Err(error),
        }
    }
    pub async fn prepare(
        &self,
        provider_id: SpeechProviderId,
        options: Option<SpeechPreparationOptions>,
    ) -> Result<(), R::Error> {
        match self.remote.prepare(provider_id, options).await {
            RemoteResult::Ok(()) => Ok(()),
            RemoteResult::Err(error) => Err(error),
        }
    }
    pub async fn cancel_preparation(&self, provider_id: SpeechProviderId) -> Result<(), R::Error> {
        match self.remote.cancel_preparation(provider_id).await {
            RemoteResult::Ok(()) => Ok(()),
            RemoteResult::Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRemote {
        calls: Mutex<Vec<&'static str>>,
    }

    #[async_trait]
    impl SpeechRemoteTransport for FakeRemote {
        type Error = String;
        async fn transcribe(
            &self,
            _request: TranscriptionRequest,
            _signal: VoiceAbortSignal,
        ) -> RemoteResult<Transcript, Self::Error> {
            RemoteResult::Ok(Transcript {
                text: "text".into(),
                audio_seconds: 1.0,
                inference_seconds: 0.1,
            })
        }
        async fn configure(&self, _patch: SpeechSelectionPatch) -> RemoteResult<(), Self::Error> {
            self.calls.lock().unwrap().push("configure");
            RemoteResult::Err("offline".into())
        }
        async fn prepare(
            &self,
            _provider_id: SpeechProviderId,
            _options: Option<SpeechPreparationOptions>,
        ) -> RemoteResult<(), Self::Error> {
            self.calls.lock().unwrap().push("prepare");
            RemoteResult::Ok(())
        }
        async fn cancel_preparation(
            &self,
            _provider_id: SpeechProviderId,
        ) -> RemoteResult<(), Self::Error> {
            self.calls.lock().unwrap().push("cancel");
            RemoteResult::Err("offline".into())
        }
    }

    #[test]
    fn commands_unwrap_remote_failures_but_transcribe_preserves_carrier() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let actions = VoiceRemoteActions::new(FakeRemote::default());
            assert_eq!(
                actions
                    .configure(SpeechSelectionPatch {
                        provider_id: None,
                        language: Some("zh".into()),
                    })
                    .await
                    .unwrap_err(),
                "offline"
            );
            actions
                .prepare(SpeechProviderId::from("local"), None)
                .await
                .unwrap();
            assert_eq!(
                actions
                    .cancel_preparation(SpeechProviderId::from("local"))
                    .await
                    .unwrap_err(),
                "offline"
            );
            assert!(
                actions
                    .transcribe(
                        TranscriptionRequest {
                            audio_base64: String::new(),
                            provider_id: None,
                            language: None,
                        },
                        VoiceAbortSignal::aborted("test")
                    )
                    .await
                    .is_ok()
            );
        });
    }
}
