//! Client application of the plugin-events baseline and increments.

use dsh_prelude::serde::{self, Deserialize, Serialize};

mod transport;
pub use transport::{ClientFollow, FollowEnd, Generation, HostEvents, HostFollow};

pub const ENDPOINT: &str = "pluginEvents/follow";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "serde", tag = "type", rename_all = "lowercase")]
pub enum Frame<G> {
    Baseline {
        graph: G,
    },
    Graph {
        graph: G,
    },
    Rebuilt {
        id: String,
        rev: String,
    },
    #[serde(other)]
    Other,
}

pub fn retry_after_failure(code: &str) -> bool {
    matches!(
        code,
        "gateway/carrier-lost" | "gateway/invocation-unavailable" | "gateway/service-unavailable"
    )
}

pub trait Entries<G> {
    type Error;

    fn sync(&mut self, graph: G) -> Result<(), Self::Error>;
    fn reload(&mut self, id: String, rev: String) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    AcceptBaseline,
    Increment,
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error<E> {
    MissingBaseline,
    DuplicateBaseline,
    Entries(E),
}

#[derive(Default)]
pub struct Follower {
    generation: Option<u64>,
    accepted: bool,
}

impl Follower {
    pub fn receive<G, S: Entries<G>>(
        &mut self,
        generation: u64,
        frame: Frame<G>,
        entries: &mut S,
    ) -> Result<Delivery, Error<S::Error>> {
        match self.generation {
            Some(current) if generation < current => return Ok(Delivery::Ignored),
            Some(current) if generation == current => {}
            _ => {
                self.generation = Some(generation);
                self.accepted = false;
            }
        }
        if let Frame::Baseline { graph } = frame {
            if self.accepted {
                return Err(Error::DuplicateBaseline);
            }
            entries.sync(graph).map_err(Error::Entries)?;
            self.accepted = true;
            return Ok(Delivery::AcceptBaseline);
        }
        if !self.accepted {
            return Err(Error::MissingBaseline);
        }
        match frame {
            Frame::Graph { graph } => entries.sync(graph).map_err(Error::Entries)?,
            Frame::Rebuilt { id, rev } => entries.reload(id, rev).map_err(Error::Entries)?,
            Frame::Other => return Ok(Delivery::Ignored),
            Frame::Baseline { .. } => unreachable!(),
        }
        Ok(Delivery::Increment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json;

    #[derive(Default)]
    struct Graph {
        current: u32,
        rebuilds: Vec<(String, String)>,
    }

    impl Entries<u32> for Graph {
        type Error = &'static str;

        fn sync(&mut self, graph: u32) -> Result<(), Self::Error> {
            if graph == 0 {
                return Err("invalid graph");
            }
            self.current = graph;
            Ok(())
        }

        fn reload(&mut self, id: String, rev: String) -> Result<(), Self::Error> {
            self.rebuilds.push((id, rev));
            Ok(())
        }
    }

    #[test]
    fn retries_require_an_applied_baseline_before_accepting_updates() {
        let mut follower = Follower::default();
        let mut graph = Graph::default();
        let baseline = |graph| Frame::Baseline { graph };
        assert_eq!(
            follower.receive(1, baseline(4), &mut graph),
            Ok(Delivery::AcceptBaseline)
        );
        assert_eq!(
            follower.receive(1, baseline(6), &mut graph),
            Err(Error::DuplicateBaseline)
        );
        assert_eq!(
            follower.receive(2, baseline(0), &mut graph),
            Err(Error::Entries("invalid graph"))
        );
        assert_eq!(
            follower.receive(2, Frame::Graph { graph: 6 }, &mut graph),
            Err(Error::MissingBaseline)
        );
        assert_eq!(graph.current, 4);
        assert_eq!(
            follower.receive(2, baseline(5), &mut graph),
            Ok(Delivery::AcceptBaseline)
        );
        let future = serde_json::from_str(r#"{"type":"future","details":{}}"#).unwrap();
        assert_eq!(
            follower.receive(2, future, &mut graph),
            Ok(Delivery::Ignored)
        );
        let rebuild =
            serde_json::from_str(r#"{"type":"rebuilt","id":"plugin","rev":"r2"}"#).unwrap();
        assert_eq!(
            follower.receive(2, rebuild, &mut graph),
            Ok(Delivery::Increment)
        );
        assert_eq!(
            follower.receive(1, baseline(7), &mut graph),
            Ok(Delivery::Ignored)
        );
        assert_eq!(graph.current, 5);
        assert_eq!(graph.rebuilds, [("plugin".into(), "r2".into())]);
    }
}
