//! Host-stream read state machine.
//!
//! The browser hook owns abort/dispose timing. In the native port, the transport owner drives these
//! exact transitions from its async task; GPUI only consumes the snapshot.

/// Why a stream stopped: a remote error code/message, `ended` when the host closed it, or null while running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamStop {
    pub code: String,
    pub message: String,
}

pub const ENDED_CODE: &str = "ended";

#[derive(Clone, Debug, PartialEq)]
pub struct StreamRead<F> {
    pub key: Option<String>,
    pub frame: Option<F>,
    pub stopped: Option<StreamStop>,
    pub attempt: u64,
}

impl<F> Default for StreamRead<F> {
    fn default() -> Self {
        Self {
            key: None,
            frame: None,
            stopped: None,
            attempt: 0,
        }
    }
}

impl<F> StreamRead<F> {
    /// Open a key or retry the current key. Frames of a previous key never leak into the new one.
    pub fn open(&mut self, key: impl Into<String>) {
        let key = key.into();
        if self.key.as_deref() != Some(key.as_str()) {
            self.frame = None;
        }
        self.key = Some(key);
        self.stopped = None;
    }

    pub fn frame(&mut self, key: &str, frame: F) {
        if self.key.as_deref() == Some(key) {
            self.frame = Some(frame);
            self.stopped = None;
        }
    }

    pub fn stop(&mut self, key: &str, stop: StreamStop) {
        if self.key.as_deref() == Some(key) {
            self.stopped = Some(stop);
        }
    }

    pub fn stop_ended(&mut self, key: &str) {
        self.stop(
            key,
            StreamStop {
                code: ENDED_CODE.into(),
                message: String::new(),
            },
        );
    }

    pub fn retry(&mut self) {
        self.attempt += 1;
        self.stopped = None;
    }

    pub fn close_key(&mut self) {
        self.key = None;
        self.frame = None;
        self.stopped = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changing_key_drops_prior_frame() {
        let mut read = StreamRead::default();
        read.open("a");
        read.frame("a", 1);
        read.open("b");
        assert_eq!(read.frame, None);
        read.frame("a", 2);
        assert_eq!(read.frame, None);
        read.frame("b", 3);
        assert_eq!(read.frame, Some(3));
    }
}
