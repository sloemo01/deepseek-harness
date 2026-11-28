# Profile configuration editor

English | [中文](README.zh.md)

Mount `ConfigEditorPlugin` with the active profile patch and a `LiveProfile` adapter from the Loader owner. Return live, addressable entries belonging to that profile. Preserve entry revision identity through reconciliation. Validate against the active plugin schema and reconcile with the same Loader path used for profile reload.

If the profile uses HMR, mount HMR before the editor. The editor uses the HMR queue so file edits and automatic reloads cannot overlap. Without HMR, share the supplied mutex with profile mutations in the same process. Cooperating processes take the profile’s `.dsh-profile.lock` before modifying its configuration.
