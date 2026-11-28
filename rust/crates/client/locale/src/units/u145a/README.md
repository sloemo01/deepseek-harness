# Native locale runtime

Construct the runtime with the shell's ordered OS language tags and the Host's optional `locale.preference`. The settings action calls `select` and writes its returned canonical ID, even if the language does not change. Incoming Host updates use `adopt_preference` without writing it back. Keep an unavailable preference so reloading the corresponding language pack restores it.

Feature packages register dictionaries by namespace; plugin unload calls `unregister` with the returned token. The composition root can own the runtime as a GPUI global and invalidate active views when the snapshot revision changes. Shell-level locale propagation should compare the active ID, not the revision, because dictionaries can change without switching languages.
