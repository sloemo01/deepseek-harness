# GPUI asset parity audit

The native shell embeds three Montserrat faces and has generated projections for the core icon glyphs, design-platform palette, and three locale namespaces. Most source assets have no identified native counterpart. This audit validates files and generated tables; it does not establish pixel parity or delivery of More and Settings.

## Inventory and checks

[The parity manifest](asset-parity.json) records SHA-256 and byte length per oracle file, the native counterpart where known, and a separate digest for each native file inspected. The [existing migration inventory](../asset-inventory.json) is unchanged. This manifest includes tracked image, vector, font, and stylesheet files under `apps/` and `packages/`; locale JSON/YAML under locale directories; the PWA manifest; the Montserrat license; and source files selected by theme and locale naming or inline SVG and image data markers. Tests and fixtures are included, so the number marked missing is **not** the number of assets the native app must ship.

| Status | Meaning |
| --- | --- |
| `present` | The oracle bytes are embedded through `include_bytes!` or match a tracked native asset. This does not verify a caller or installer. |
| `generated` | The mapped native Rust output matches regeneration from the current oracle. Multiple oracle files can map to one output; a mapping does not establish coverage of every key or consumer in the input. |
| `missing` | No explicit embedding, generated mapping, same-path native counterpart, or byte-identical native asset was found. |
| `mismatch` | The native counterpart differs from the oracle bytes or the regenerated projection. |
| `corrupt` | An applicable integrity check failed; the manifest records which file did not parse. |

The source-side `generated_by` annotation identifies the [four Web install icons](../../../apps/web/scripts/render-app-icons.ts) and [Windows tray ICO](../../../apps/desktop/scripts/render-tray-icon.ts). Their being generated upstream does not make them available to GPUI. These entries are checked against their committed bytes, not a fresh render of the two TypeScript generators.

From the repository root, run the focused checks below with Cargo, rustfmt, Git, and Python 3 installed:

```sh
cargo fmt --manifest-path rust/migration/validation/asset-parity/Cargo.toml -- --check
cargo check --locked --manifest-path rust/migration/validation/asset-parity/Cargo.toml
cargo test --locked --manifest-path rust/migration/validation/asset-parity/Cargo.toml
```

On an intentional asset change, use `cargo run --locked --manifest-path rust/migration/validation/asset-parity/Cargo.toml -- snapshot` to refresh the manifest and review the findings. The default `check` command and the test fail on inventory drift, not on known gaps already recorded. Regeneration runs the [existing native projection generator](../../crates/ui-prelude/tools/gen_assets.py) into a scratch directory without writing to product code. The validator parses standalone SVGs and the emitted icon SVG strings with usvg, decodes shipped PNG/WebP/ICO payloads with `image`, decompresses WOFF2 and parses the resulting OpenType faces, parses locale JSON, and checks the ICNS container header. It hashes but does not interpret arbitrary inline JSX, CSS layouts, YAML dictionaries, or any dependency-supplied assets.

## Findings

The manifest covers 3,274 source files: 3 present, 13 mapped to matching generated output, 3,258 missing, 0 mismatched, and 0 corrupt under the checks above.

| Area | Native coverage and remaining work |
| --- | --- |
| Icons | The generated projection matches [the default artwork](../../../packages/client/ui-primitives/src/icons/artwork.ts): 106 glyphs in Regular and Medium and one fish logo, or 213 standalone SVG strings. This does not cover inline feature icons, official plugin artwork, file-type artwork, launcher/install icons, or icons supplied by live plugins. |
| Fonts | The [asset source](../../crates/ui-prelude/src/assets.rs) embeds all three [Montserrat](../../../packages/client/ui-theme/src/styles/brand-font.css) faces. CoreGraphics accepted them on this Mac. Native redistribution evidence for the OFL, Windows/Linux font registration, system fallback and shaping, and the dependency-supplied [KaTeX faces](../../../apps/web/katex-fonts.ts) are not established. |
| Colors and themes | The generated palette matches the current [design-platform CSS](../../../packages/client/ui-theme/src/styles/design-platform.css) transform for 237 tokens in light, dark, macOS light, and macOS dark. This checks resolved table values against the generator, not independently against browser-computed styles. Base styles, component styles, runtime theme overrides, translucency, and terminal/theme-specific colors still need usage and screenshot checks. |
| Images | No standalone Rust image files were identified. Native mappings are absent for the [brand atlas](../../../packages/client/ui-brand-official/src/client/assets), [running whale](../../../packages/client/ui-chat/src/client/assets), and [Account onboarding artwork](../../../packages/client/ui-settings-account/src/client/assets), including language and dark-mode variants. Web and OS launcher packaging are separate from image rendering. |
| Locale | The generated tables match 3,594 parsed messages from common, sidebar, and conversation sources. They do not validate locale fallback, interpolations at callers, text direction or clipping, other package dictionaries, or installer localization. Map the More and Settings contributions to their locale owners before accepting those screens. |

## GPUI embedding constraints

- `Application::with_assets` installs an `AssetSource`; implement stable lookup keys for `load` and prefix listing for `list`. The current `DshAssets` serves generated glyphs, the fish logo and the font byte slices. A future embedded asset directory could use `rust-embed` or a compile-time `include_bytes!` registry. Validate actual installer resources and run the installed app with the source checkout absent.
- In GPUI 0.2.1, `svg().path(...)` rasterizes an SVG to an **alpha mask** and applies a single foreground color. Use it for monochrome glyphs. Use the color-preserving `img`/SVG pixmap path or pre-render for multicolor artwork. Convert browser sprite symbols into standalone documents; flatten external references and check clipping, gradients, stroke scaling, opacity, and device scale. SVG parse success does not establish that the rendered pixels match.
- The monochrome atlas key uses asset path and pixel size. If the app starts changing icon bytes at runtime, test cache invalidation or use a revisioned key; replacing bytes under the same key does not by itself evict a rendered sprite.
- `AssetSource` lookup does not register fonts: the app calls `TextSystem::add_fonts` through the prelude initialization. If a GPUI backend rejects WOFF2, test an equivalent OpenType payload with the original face weights and license. Verify family selection and fallback metrics on each platform separately.

No visual comparison was run. The next acceptance check is to compare native and reference screenshots across light/dark, scale factors and representative locales, including each nested More and Settings panel and the installer and tray where applicable.
