# Plugin events

English | [中文](README.zh.md)

The authorized carrier follows `pluginEvents/follow` and passes ordered frames with a monotonically increasing generation ID. Its first frame must be a baseline; acknowledge the carrier only after `AcceptBaseline`. Retry on carrier loss, service end, or `retry_after_failure`; a retry retains the previous graph until the new baseline applies.

The embedder supplies the graph type and serial `Entries` adapter. Use `ClientFollow` to turn access changes and transport termination into generation-scoped follows. Cancel the old transport on access withdrawal and use the carrier's retry scheduling when it reports `FollowEnd::Retry`. Protocol errors terminate the follow. Entry-operation errors are returned for reporting and do not mutate the accepted generation.

The Host mounts `HostEvents` at the authorized stream endpoint, supplies its per-principal graph projection, and forwards graph/rebuild notifications. Each follow registers before projecting its baseline. Dropping the follow unsubscribes it and dropping the service closes every follow. The RPC/Loader owners still mount the endpoint and dispatch the signals.
