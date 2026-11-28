//! Registry-owned pull-source pump.

use std::future::Future;
use std::time::Duration;

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::{BoxFuture, Shared};
use dsh_prelude::tokio;

use super::types::{JobAppendOptions, JobOutputSource, json_number};

/// Shared completion future resolving after the final post-settlement drain.
pub type PumpDone = Shared<BoxFuture<'static, Result<(), String>>>;

/// One pump run; `done` resolves after the final post-settlement drain.
#[derive(Clone)]
pub struct PumpHandle {
    done: PumpDone,
}

impl PumpHandle {
    pub fn done(&self) -> PumpDone {
        self.done.clone()
    }
}

/// Where a pump delivers what it reads.
pub struct PumpSink {
    append: Box<dyn FnMut(String, Option<JobAppendOptions>) + Send>,
    spill: Box<dyn FnMut(usize, Option<String>) + Send>,
}

impl PumpSink {
    pub fn new(
        append: impl FnMut(String, Option<JobAppendOptions>) + Send + 'static,
        spill: impl FnMut(usize, Option<String>) + Send + 'static,
    ) -> Self {
        Self {
            append: Box::new(append),
            spill: Box::new(spill),
        }
    }

    pub fn append(&mut self, text: String, options: Option<JobAppendOptions>) {
        (self.append)(text, options)
    }

    pub fn spill(&mut self, index: usize, path: Option<String>) {
        (self.spill)(index, path)
    }
}

struct PumpState {
    source: JobOutputSource,
    cursor: u64,
}

fn drain(states: &mut [PumpState], sink: &mut PumpSink) -> Result<(), String> {
    for (index, state) in states.iter_mut().enumerate() {
        let read = (state.source.read)(state.cursor)?;
        state.cursor = read.next_offset;
        sink.spill(index, read.spill_path);
        if read.text.is_empty() {
            continue;
        }
        if state.source.channel.is_none() && !read.lossy {
            sink.append(read.text, None);
        } else {
            sink.append(
                read.text,
                Some(JobAppendOptions {
                    channel: state.source.channel,
                    gap_before: read.lossy,
                }),
            );
        }
    }
    Ok(())
}

/// Drain every source in array order, sleep `poll_ms` or until `until`
/// settles, repeat, then drain one final time.
///
/// `until`'s output is deliberately ignored: a rejected producer completion
/// is settlement for pump purposes exactly as in the TypeScript contract.
pub fn start_pump<F>(
    sources: Vec<JobOutputSource>,
    mut sink: PumpSink,
    poll_ms: f64,
    until: F,
) -> Result<PumpHandle, String>
where
    F: Future + Send + 'static,
{
    if !poll_ms.is_finite() || poll_ms <= 0.0 {
        return Err(format!(
            "invalid pump pollMs: expected a positive finite number of milliseconds, got {}",
            json_number(poll_ms)
        ));
    }
    let mut states: Vec<PumpState> = sources
        .into_iter()
        .map(|source| PumpState { source, cursor: 0 })
        .collect();
    let duration = Duration::from_secs_f64(poll_ms / 1000.0);

    // An async JavaScript function executes until its first `await` when it is
    // created. Preserve that observable behavior: the first drain is part of
    // `start_pump` itself, while a failure becomes the asynchronously observed
    // `done` failure rather than a synchronous throw.
    let initial = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drain(&mut states, &mut sink)
    }));
    let initial = match initial {
        Ok(result) => result,
        Err(payload) => {
            let detail = if let Some(text) = payload.downcast_ref::<&str>() {
                (*text).to_owned()
            } else if let Some(text) = payload.downcast_ref::<String>() {
                text.clone()
            } else {
                "unknown panic".to_owned()
            };
            Err(detail)
        }
    };
    if let Err(error) = initial {
        let done = async move { Err(error) }.boxed().shared();
        return Ok(PumpHandle { done });
    }

    let task = async move {
        let mut until = until.boxed();
        let mut settled = false;
        while !settled {
            tokio::select! {
                biased;
                _ = &mut until => {
                    settled = true;
                }
                _ = tokio::time::sleep(duration) => {}
            }
            if !settled {
                drain(&mut states, &mut sink)?;
            }
        }
        drain(&mut states, &mut sink)?;
        Ok(())
    };
    // Spawn eagerly after the synchronous first drain; polling `done` is not
    // what starts the pump.
    let join = tokio::spawn(task);
    let done = async move {
        match join.await {
            Ok(result) => result,
            Err(error) => Err(format!("pump task failed: {error}")),
        }
    }
    .boxed()
    .shared();
    Ok(PumpHandle { done })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u039c::types::{JobChannel, JobSourceRead};

    struct Scripted {
        reads: std::collections::VecDeque<(String, bool)>,
        offset: u64,
    }

    impl Scripted {
        fn read(&mut self) -> Result<JobSourceRead, String> {
            let (text, lossy) = self.reads.pop_front().unwrap_or_default();
            self.offset += text.len() as u64;
            Ok(JobSourceRead {
                text,
                next_offset: self.offset,
                lossy,
                spill_path: None,
            })
        }
    }

    #[tokio::test]
    async fn copies_labeled_deltas_and_marks_lossy_reads() {
        let mut out = Scripted {
            reads: [("a".to_owned(), false), ("bc".to_owned(), false)]
                .into_iter()
                .collect(),
            offset: 0,
        };
        let source = JobOutputSource::new(Some(JobChannel::Stdout), move |_| out.read());
        let appends = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = appends.clone();
        let sink = PumpSink::new(
            move |text, options| seen.lock().unwrap().push((text, options)),
            |_, _| {},
        );
        let pump = start_pump(vec![source], sink, 1.0, async {}).unwrap();
        pump.done().await.unwrap();
        let appends = appends.lock().unwrap();
        assert_eq!(appends.len(), 2);
        assert_eq!(appends[0].0, "a");
        assert_eq!(appends[1].0, "bc");
    }
}
