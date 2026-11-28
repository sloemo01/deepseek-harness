# Plugin events

The authorized carrier follows `pluginEvents/follow` and passes ordered frames with a monotonically increasing generation ID. Its first frame must be a baseline; acknowledge the carrier only after `AcceptBaseline`. Retry on carrier loss, service end, or `retry_after_failure`; a retry retains the previous graph until the new baseline applies.

The embedder supplies the graph type and the serial `Entries` adapter. Protocol errors terminate the follower. Entry-operation errors are returned for reporting and do not mutate the accepted generation. This module has no JavaScript or browser UI dependency.
