//! Rust/WASM first-run browser application shell.
//!
//! The DOM structure, class geometry, artwork, copy, and stylesheet inputs in
//! this module are mechanically derived from the TypeScript oracle files named
//! by VIS-WEB-001 (`AppFrame`, `SidebarRoot`, `ConversationRoot`, `HeroShell`,
//! and `InputBar`). Rendered classes keep the oracle CSS-module key text with a
//! module prefix because CSS Modules hashing is a bundler artifact rather than
//! product behavior.

#![cfg(target_arch = "wasm32")]

use leptos::prelude::*;
use wasm_bindgen::prelude::wasm_bindgen;

const STYLE: &str = include_str!("browser_shell.css");
const FISH_PATH: &str = "M22.9168 1.43018C22.6713 1.31018 22.5658 1.53918 22.4223 1.65519C22.3733 1.69269 22.3318 1.74169 22.2903 1.78669C21.9317 2.1697 21.5127 2.42121 20.9657 2.39121C20.1657 2.34621 19.4827 2.59771 18.8787 3.20973C18.7502 2.45521 18.3236 2.0047 17.6746 1.71569C17.3351 1.56568 16.9916 1.41518 16.7536 1.08867C16.5876 0.856163 16.5421 0.597155 16.4591 0.341647C16.4061 0.187643 16.3536 0.0301382 16.1761 0.00363739C15.9836 -0.0263635 15.9081 0.135141 15.8326 0.270145C15.5306 0.822162 15.4136 1.43018 15.4251 2.0462C15.4516 3.43174 16.0366 4.53527 17.1991 5.3203C17.3311 5.4103 17.3651 5.5003 17.3236 5.63181C17.2441 5.90231 17.1501 6.16482 17.0671 6.43533C17.0141 6.60784 16.9351 6.64584 16.7501 6.57033C16.1121 6.30383 15.5611 5.90931 15.074 5.4328C14.2475 4.63328 13.5 3.75075 12.568 3.05973C12.349 2.89822 12.13 2.74822 11.9034 2.60522C10.9524 1.68169 12.028 0.923165 12.277 0.833162C12.5375 0.739159 12.3675 0.41615 11.5259 0.42015C10.6844 0.42365 9.91439 0.705658 8.93286 1.08117C8.78935 1.13767 8.63835 1.17867 8.48384 1.21267C7.59332 1.04367 6.66829 1.00617 5.70226 1.11517C3.88321 1.31768 2.43016 2.1777 1.36213 3.64575C0.0790928 5.4103 -0.222916 7.41536 0.146595 9.50642C0.535106 11.7105 1.66014 13.535 3.38869 14.9616C5.18125 16.4406 7.24581 17.1657 9.60138 17.0266C11.0319 16.9441 12.6245 16.7526 14.421 15.2321C14.874 15.4576 15.3496 15.5476 16.1381 15.6151C16.7456 15.6716 17.3306 15.5851 17.7836 15.4911C18.4931 15.3411 18.4441 14.6841 18.1876 14.5636C16.1081 13.595 16.5646 13.9891 16.1496 13.67C17.2061 12.42 18.8202 10.1979 19.3182 7.17235C19.3672 6.83834 19.4297 6.36783 19.4222 6.09732C19.4182 5.93231 19.4562 5.86831 19.6447 5.84931C20.1657 5.78931 20.6712 5.64681 21.1357 5.3913C22.4833 4.65528 23.0268 3.44624 23.1548 1.9972C23.1738 1.77569 23.1508 1.54668 22.9168 1.43018ZM11.1749 14.4736C9.15936 12.889 8.18184 12.3675 7.77832 12.39C7.40081 12.4125 7.46881 12.8445 7.55182 13.126C7.63882 13.404 7.75182 13.5955 7.91033 13.8396C8.01983 14.0011 8.09533 14.2411 7.80083 14.4216C7.15181 14.8231 6.02327 14.2866 5.97027 14.2601C4.65673 13.4865 3.5587 12.4655 2.78467 11.069C2.03715 9.72493 1.60314 8.28289 1.53164 6.74384C1.51264 6.37233 1.62214 6.24082 1.99215 6.17332C2.47916 6.08332 2.98118 6.06432 3.46769 6.13582C5.52476 6.43633 7.27581 7.35586 8.74385 8.8129C9.58188 9.64243 10.2159 10.634 10.8689 11.6025C11.5634 12.631 12.3105 13.611 13.262 14.4146C13.598 14.6961 13.866 14.9101 14.1225 15.0681C13.349 15.1546 12.058 15.1731 11.1749 14.4746L11.1749 14.4736ZM12.141 8.25988C12.141 8.09488 12.273 7.96338 12.439 7.96338C12.4765 7.96338 12.5105 7.97088 12.541 7.98188C12.5825 7.99688 12.6205 8.01938 12.6505 8.05338C12.7035 8.10588 12.7335 8.18088 12.7335 8.25988C12.7335 8.42489 12.6015 8.55639 12.4355 8.55639C12.2695 8.55639 12.141 8.42489 12.141 8.25988ZM15.1415 9.79893C14.949 9.87793 14.7565 9.94544 14.5715 9.95294C14.2845 9.96794 13.9715 9.85143 13.8015 9.70893C13.5375 9.48742 13.3485 9.36342 13.2695 8.97691C13.2355 8.8119 13.2545 8.55639 13.2845 8.40989C13.3525 8.09438 13.277 7.89187 13.0545 7.70787C12.8735 7.55786 12.643 7.51636 12.39 7.51636C12.2955 7.51636 12.209 7.47486 12.1445 7.44136C12.039 7.38886 11.9519 7.25735 12.035 7.09585C12.0615 7.04335 12.19 6.91584 12.22 6.89334C12.5635 6.69784 12.9595 6.76184 13.326 6.90834C13.6655 7.04735 13.9225 7.30236 14.292 7.66287C14.6695 8.09838 14.7375 8.21838 14.9525 8.54539C15.1225 8.8009 15.277 9.06341 15.3831 9.36392C15.4471 9.55142 15.3641 9.70493 15.1415 9.79893Z";

fn panel_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M13.5 1.5H2.5C1.94772 1.5 1.5 1.94772 1.5 2.5V13.5C1.5 14.0523 1.94772 14.5 2.5 14.5H13.5C14.0523 14.5 14.5 14.0523 14.5 13.5V2.5C14.5 1.94772 14.0523 1.5 13.5 1.5Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M5.5 1.5V14.5" stroke="currentColor"></path></svg> }
}
fn plus_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1.3" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M8 2V14" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M2 8H14" stroke="currentColor"></path></svg> }
}
fn chevron_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="1 1 14 14" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M4 6L7.29289 9.29289C7.68342 9.68342 8.31658 9.68342 8.70711 9.29289L12 6" stroke="currentColor"></path></svg> }
}
fn folder_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M1.50439 3.11059C1.50439 2.55831 1.95211 2.1106 2.50439 2.1106H5.43389C5.67773 2.1106 5.91318 2.19969 6.09593 2.36113L7.71649 3.79265C7.89924 3.95409 8.1347 4.04319 8.3785 4.04319H13.4958C14.0481 4.04319 14.4958 4.4909 14.4958 5.04319V12.8894C14.4958 13.4417 14.0481 13.8894 13.4958 13.8894H2.50439C1.95211 13.8894 1.50439 13.4417 1.50439 12.8894V4.04319V3.11059Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M3.63501 7.66614H12.3647" stroke="currentColor"></path></svg> }
}
fn send_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" aria-hidden="true"><path d="M8.3125 0.980183C8.66767 1.0531 8.97902 1.20418 9.2627 1.43233C9.48724 1.61297 9.73029 1.85793 9.97949 2.10714L14.707 6.83468L13.293 8.24874L9 3.95577V15.0417H7V3.95577L2.70703 8.24874L1.29297 6.83468L6.02051 2.10714C6.26971 1.85793 6.51277 1.61297 6.7373 1.43233C6.97662 1.23986 7.28445 1.04402 7.6875 0.980183C7.8973 0.947006 8.1031 0.95516 8.3125 0.980183Z" fill="currentColor"></path></svg> }
}
fn fish(size: u32, class: &'static str) -> impl IntoView {
    view! { <svg class=class width=size height=(size * 18) / 24 viewBox="0 0 24 18" fill="none" aria-hidden="true"><path d=FISH_PATH fill="currentColor"></path></svg> }
}

#[component]
fn Sidebar(collapsed: RwSignal<bool>) -> impl IntoView {
    view! {
      <div class=move || if collapsed.get() { "sb-root sb-collapsed" } else { "sb-root sb-wide" }>
        <div class="sb-topStrip" data-window-drag>
          <button type="button" class="sb-iconButton toggle" aria-label="Toggle left sidebar" on:click=move |_| collapsed.update(|value| *value = !*value)>
            <span class="sb-panelIcon">{panel_icon(16)}</span><span class="sb-railMark">{fish(20, "")}</span>
          </button>
        </div>
        <div class="sb-logoRow" data-window-drag>
          <button type="button" class="sb-brand" aria-label="New session">
            <span class="sb-brandIdentity"><span class="sb-brandMark">{fish(24, "")}</span><span class="sb-brandName">"DeepSeek"</span></span>
          </button>
        </div>
        <div class="sb-newSessionRow"><button type="button" class="sb-newSession" aria-label="New session">{plus_icon(14)}<span class="sb-newSessionLabel sb-wide">"New Session"</span></button></div>
        <div class="sb-panelList" role="list"></div>
        <div class="sb-regionArea" aria-label="Workspaces and sessions"></div>
        <div class="sb-footArea"><div class="sb-footerActions"></div><div class="sb-settingsArea"></div></div>
      </div>
    }
}

#[component]
fn Composer(draft: RwSignal<String>) -> impl IntoView {
    let empty = move || draft.with(|text| text.is_empty());
    view! {
      <div class="ib-root ib-hero">
        <div class="ib-dock"></div>
        <div class="ib-card" data-composer-card>
          <div class="ib-scroll"><div class="ib-grow">
            <textarea class="ib-input" bind:value=draft rows=2 aria-label="Message DeepSeek" placeholder="Message DeepSeek"></textarea>
            <Show when=empty><div class="ib-placeholder">"Message DeepSeek"</div></Show>
          </div></div>
          <div class="ib-row">
            <div class="ib-tools"><button type="button" class="ib-add" aria-label="Commands" aria-haspopup="listbox">{plus_icon(14)}</button><div class="ib-modes"></div></div>
            <div class="ib-trailing"><div class="ib-standardControls"></div><button type="button" class="ib-primary" aria-label="Send" disabled=empty>{send_icon(16)}</button></div>
          </div>
        </div>
      </div>
    }
}

#[component]
fn Hero(draft: RwSignal<String>) -> impl IntoView {
    let menu_open = RwSignal::new(false);
    view! {
      <div class="hs-root"><div class="hs-stack">
        <div class="hs-headline"><span class="hs-fishHitbox">{fish(34, "hs-fish")}</span><span class="hs-titleGroup"><span>"Into the Unknown"</span><span class="hs-previewBadge">"Preview"</span></span></div>
        <div class="hs-body"><div class="hs-workspaceRow">
          <button type="button" class="hs-workspace" aria-label="Choose workspace" aria-haspopup="menu" aria-expanded=move || menu_open.get().to_string() on:click=move |_| menu_open.update(|open| *open = !*open)>
            <span class="hs-folder">{folder_icon(16)}</span><span class="hs-workspaceLabel">"Choose workspace"</span><span class="hs-chevron">{chevron_icon(12)}</span>
          </button>
          <Show when=move || menu_open.get()><div class="dsh-workspace-menu" role="menu"><button type="button" disabled>"No workspace connection"</button></div></Show>
        </div>
        <Composer draft=draft/>
        </div>
      </div></div>
    }
}

#[component]
fn BrowserApp() -> impl IntoView {
    let collapsed = RwSignal::new(false);
    let draft = RwSignal::new(String::new());
    view! {
      <style>{STYLE}</style>
      <div class="dsh-wasm-root">
        <div class="af-frame" style=move || format!("grid-template-columns: {}px minmax(0px, 1fr) minmax(0px, 0px);", if collapsed.get() { 56 } else { 280 })>
          <div class="af-sidebarCol"><Sidebar collapsed=collapsed/></div>
          <div class="af-centerCol"><div class="af-mainPanel">
            <div class="cr-root" data-phase="hero">
              <div class="cr-header cr-headerBlank"><div class="cr-titleRow"><div class="cr-titleCluster"></div><div class="cr-headerUtilities"></div><div class="cr-headerCorner"></div></div></div>
              <div class="cr-body"><div class="cr-scrollBody"><div class="cr-composerSeat cr-composerHero"><Hero draft=draft/></div></div></div>
            </div>
          </div></div>
          <div class="af-rightbarCol"></div>
          <div class="af-bottomRow"></div><div class="af-overlayLayer"></div>
        </div>
        <div class="dsh-connection-banner" role="status">"Host connection is unavailable; workspace and session state are not yet connected."</div>
      </div>
    }
}

#[wasm_bindgen(start)]
pub fn start_browser_app() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(BrowserApp);
}
