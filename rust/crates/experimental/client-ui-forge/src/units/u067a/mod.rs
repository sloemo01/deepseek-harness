//! Migration unit `u067a`: branch-name rules, commit-range checks, the lens
//! version hash, the `.gitattributes` wildmatch translator, and the two
//! browser memory caches, transcribed from
//! `packages/experimental/client-ui-forge/src`.
//!
//! Two oracle files have no runtime behavior in the native product and are
//! accounted for here:
//!
//! - `css-modules.d.ts` declared the type of `*.module.css` imports for the
//!   browser bundler. The native rewrite carries styling in GPUI render code
//!   inside `u056c`, so the declaration maps to no Rust item; the class
//!   semantics it typed are translated node-by-node in the GPUI views.
//! - `tsdown.config.ts` configured the browser bundle (`clientBundle` with
//!   entries `["lib/types/index.js"]` and `hostPhase: true`). The native
//!   product has no TypeScript bundling step; the configuration's only
//!   externally visible content — which entries the browser bundle exposed —
//!   is preserved as data in [`bundle_config`].

pub mod branch_name;
pub mod bundle_config;
pub mod commit_range;
pub mod lens_version;
pub mod patch_cache;
pub mod review_cache;
pub mod wildmatch;

pub use branch_name::{
    BranchNameProblem, LOCAL_REF_PREFIX, REMOTE_REF_PREFIX, branch_label, branch_name_problem,
    is_remote_ref,
};
pub use commit_range::{RangeStart, range_start};
pub use lens_version::lens_version;
pub use patch_cache::{CachedPatch, PatchCache};
pub use review_cache::ReviewCache;
pub use wildmatch::wildmatch;
