# Goal composer strip

The Session owner supplies the durable goal snapshot and receives CAS commands for its exact reference. The process activation stream stays separate from that snapshot; an activation event invalidates an older read, and presentation uses the activation only when its identity and revision match.

Start and stop the source alongside its view subscription. Mount `GoalStrip` in the composer dock, project the current goal and activation, and subscribe to `Command` for RPC dispatch and settlement. The strip owns the inline editor, action focus, and error presentation. Publish successful mutations through the existing Session projection, not an optimistic replacement.
