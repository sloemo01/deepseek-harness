# Schedule UI host entry

The Loader profile row `ui-schedule` resolves `@deepseek-ai/dsh-client-ui-schedule`. Add `pub mod u160a;` to the generated schedule crate module list and map that package specifier to the host activation callback in `units::u160a`. Adapt `apply()` to the native Loader's activation signature by calling it and returning success. It requires no injected services and owns no teardown.

Keep the Host Schedule service and the native GPUI contributions from the original client entry (`u149b`) in their respective composition roots. The client entry owns its registration lifecycle and guards catalog access with `schedule/catalog`. The automation page, Session marks, task tab, and transcript cards continue to use that client registration. The TypeScript declaration for CSS imports and the tsdown artifact configuration have no native runtime contract. The GPUI components own styling and asset references.
