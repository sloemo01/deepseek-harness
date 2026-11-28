# Personalized page recommendations

English | [中文](README.zh.md)

Use the action-card adapter to register Create, Undo, Cancel, and Restore. Create, Undo, and Restore have global scope. Create is a write. Register the bundled, model-only `personalized-pages` skill at rank 600 behind the action-card feature switch. Call `recover` before applying any action, including dismissal. Forward root lifecycle events and enforce `permits_tool` in the tool executor so a Creator or its descendants cannot mutate the profile.

`Creator` runs the Cordis subagent in the reserved source directory and waits for a completed structured response with `ready: true`. Pass initial content as data, separate from the brief. The placement on the card takes precedence over placement in the brief. Ask the Creator to generate the native contribution, the manifest, and the insert-only patch. It must leave existing plugins and profile settings alone. Wait for the Creator to stop before completing cancellation.

The native view owner supplies `NativeEntries` to validate generated contributions without evaluating them. Each declaration in the patch must map to a native contribution in that bundle. The service checks bundle identity, local file containment, patch scope, and portable links before copying and revalidating it. It rejects browser client entries. Enable this plugin once the native app provides a Creator, native view validation and loading, profile mutations, and action cards.

The profile manager owns accepted installs and removals. If reloading the profile unloads this plugin, it stops waiting for the manager and reconciles against the persisted profile on reopen. Undo preserves the validated copy for Restore.
