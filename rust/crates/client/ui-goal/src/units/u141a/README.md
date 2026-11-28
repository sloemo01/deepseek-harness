# Goal composer strip

The Session owner supplies the durable goal snapshot and receives CAS commands for its exact reference. The process activation stream stays separate from that snapshot; an activation event invalidates an older read, and presentation uses the activation only when its identity and revision match.

Start and stop the source alongside its view subscription. The GPUI adapter owns the command's RPC, inline editor, focus and error presentation. Publish successful mutations through the existing Session projection, not an optimistic replacement.
