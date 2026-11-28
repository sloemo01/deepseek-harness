# Filesystem tools

Construct each tool with the filesystem provider selected for its execution world and the observation state of its live session. Compose the sandboxed provider when policy requires a mutation fence. Reads use a configurable file byte cap because the provider exposes bounded byte reads; line output has separate line and byte caps. The tool forwards cancellation before mutation and checks it while building a read window. A synchronous provider mutation that has started is allowed to settle.
