use dsh_subprocess_subprocess::units::u111c::InteractiveChild;
use dsh_subprocess_subprocess::{RunningProcess, SpawnSpec};
use serde_json::Value;
use std::{ffi::OsStr, fmt, io};

#[derive(Debug)]
pub struct RemoteError {
    pub code: Option<String>,
    pub message: String,
}
impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RemoteError {}

pub trait Transport: Send + Sync {
    fn request(&self, method: &'static str, params: Value) -> Result<Value, RemoteError>;
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>>;
    fn spawn_interactive(&self, spec: SpawnSpec) -> io::Result<InteractiveChild>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Entry<'a> {
    Helper,
    SubprocessRunner(&'a OsStr),
    PtcWorker,
}

pub fn select_entry<'a>(ptc: Option<&OsStr>, runner: Option<&'a OsStr>) -> Entry<'a> {
    if ptc == Some(OsStr::new("1")) {
        Entry::PtcWorker
    } else if let Some(runner) = runner {
        Entry::SubprocessRunner(runner)
    } else {
        Entry::Helper
    }
}

pub trait Entrypoints {
    fn helper(&self) -> io::Result<()>;
    fn subprocess_runner(&self, selection: &OsStr) -> io::Result<()>;
    fn ptc_worker(&self) -> io::Result<()>;
}

pub fn dispatch(entry: Entry<'_>, programs: &impl Entrypoints) -> io::Result<()> {
    match entry {
        Entry::Helper => programs.helper(),
        Entry::SubprocessRunner(selection) => programs.subprocess_runner(selection),
        Entry::PtcWorker => programs.ptc_worker(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_ptc_only_for_exact_opt_in_and_before_subprocess_runner() {
        let one = OsStr::new("1");
        let zero = OsStr::new("0");
        let selection = OsStr::new("runner");
        assert_eq!(select_entry(Some(one), Some(selection)), Entry::PtcWorker);
        assert_eq!(
            select_entry(Some(zero), Some(selection)),
            Entry::SubprocessRunner(selection)
        );
        assert_eq!(select_entry(Some(zero), None), Entry::Helper);
    }
}
