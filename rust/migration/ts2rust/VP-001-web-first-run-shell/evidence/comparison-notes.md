# VP-001 first-run visual comparison evidence

Captured 2026-11-28 at 1440×900. Oracle was launched with `pnpm dsh web --no-open`; Preview Notice and Get started dialogs were dismissed before capture. The Rust capture was served from the WASM dist through a local test-only proxy that forwarded `/connect` and `/api/*` to the same oracle host so `workspace/initializeDefault` could render the real Default workspace row.

## Geometry comparison

- `sidebar`: oracle (0, 0, 280×900) vs Rust (0, 0, 279×900); delta {'x': 0, 'y': 0, 'width': -1, 'height': 0}; font 14px/normal both sides.
- `brand`: oracle (45, 24, 93.59×13) vs Rust (45, 24, 93.59×13); delta {'x': 0, 'y': 0, 'width': 0.0, 'height': 0}; font 12px/13px both sides.
- `workspaces`: oracle (19, 240, 79.06×20) vs Rust (19, 240, 79.06×20); delta {'x': 0, 'y': 0, 'width': 0.0, 'height': 0}; font 14px/20px both sides.
- `heroHeadline`: oracle (740.7, 350, 201.98×32) vs Rust (740.7, 350, 201.98×32); delta {'x': 0.0, 'y': 0, 'width': 0.0, 'height': 0}; font 26px/32px both sides.
- `heroWorkspaceChip`: oracle (501.3, 410, 115.11×20) vs Rust (501.3, 410, 115.11×20); delta {'x': 0.0, 'y': 0, 'width': 0.0, 'height': 0}; font 13px/20px both sides.
- `permission`: oracle (553.3, 524, 105.25×20) vs Rust (553.3, 524, 105.25×20); delta {'x': 0.0, 'y': 0, 'width': 0.0, 'height': 0}; font 13px/20px both sides.
- `model`: oracle (1078.7, 524, 78.98×20) vs Rust (1078.7, 524, 78.98×20); delta {'x': 0.0, 'y': 0, 'width': 0.0, 'height': 0}; font 13px/20px both sides.
- `composerCard`: oracle (469.3, 442, 774.39×116) vs Rust (469.3, 442, 774.39×116); delta {'x': 0.0, 'y': 0, 'width': 0.0, 'height': 0}; font 14px/24px both sides.

## Asset/font/locale comparison

- Montserrat regular/light/medium WOFF2 files are embedded in `browser_shell.css` from the oracle asset bytes; computed font family is the same product stack on both captures.
- Fish logo path data is copied verbatim from the oracle `FishLogo` artwork. Panel, search, workspace/header, permission, model, chevron, send, and preset glyphs used by the first-run shell are copied from oracle `artwork.ts`/`PermissionIcon.tsx`; the model/data glyph is present but hidden exactly as the oracle composer does.
- English visible copy matches the oracle locale keys used in this first-run state: `DSH Local Build`, build badge `0.2.3-alpha.2-4b399c3`, `New Session`, `Plugins`, `Automation tasks`, `More`, `Workspaces`, `Default workspace`, `Into the Unknown`, `Preview`, `Standard mode`, `Describe what you want to build, / commands, @ files or sessions`, `Workspace Write`, and `Select model`.
- Composer geometry is exact in the captured metrics: x 469.30, y 442, width 774.39, height 116, radius 28px on both sides. Hero headline x/y/width/height are exact. Workspace chip text geometry is exact.

## Remaining parity caveats

- The Rust implementation is still a first-run shell, not the complete slot-composed product: workspace/model/preset/permission menus are presentational or sparse, session creation/send/follow streams are not implemented, and locale is not dynamically switched.
- Responsive auto-collapse is implemented at the 1024px breakpoint, but the sub-768px drawer/scrim and full oracle resize/drag behavior remain incomplete.
- The test proxy is evidence infrastructure only, not production backend composition.
