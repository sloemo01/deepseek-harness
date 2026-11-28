//! Rust/WASM first-run browser application shell.
//!
//! The DOM structure, class geometry, artwork, copy, and stylesheet inputs in
//! this module are mechanically derived from the TypeScript oracle files named
//! by VIS-WEB-001 (`AppFrame`, `SidebarRoot`, `ConversationRoot`, `HeroShell`,
//! and `InputBar`). Rendered classes keep the oracle CSS-module key text with a
//! module prefix because CSS Modules hashing is a bundler artifact rather than
//! product behavior.

#![cfg(target_arch = "wasm32")]

use gloo_net::http::Request;
use leptos::prelude::*;
use serde_json::{Value, json};
use uuid::Uuid;
use wasm_bindgen::{JsCast, closure::Closure, prelude::wasm_bindgen};

use crate::webclient::transport::websocket::BrowserWebSocketMux;

const FISH_PATH: &str = "M22.9168 1.43018C22.6713 1.31018 22.5658 1.53918 22.4223 1.65519C22.3733 1.69269 22.3318 1.74169 22.2903 1.78669C21.9317 2.1697 21.5127 2.42121 20.9657 2.39121C20.1657 2.34621 19.4827 2.59771 18.8787 3.20973C18.7502 2.45521 18.3236 2.0047 17.6746 1.71569C17.3351 1.56568 16.9916 1.41518 16.7536 1.08867C16.5876 0.856163 16.5421 0.597155 16.4591 0.341647C16.4061 0.187643 16.3536 0.0301382 16.1761 0.00363739C15.9836 -0.0263635 15.9081 0.135141 15.8326 0.270145C15.5306 0.822162 15.4136 1.43018 15.4251 2.0462C15.4516 3.43174 16.0366 4.53527 17.1991 5.3203C17.3311 5.4103 17.3651 5.5003 17.3236 5.63181C17.2441 5.90231 17.1501 6.16482 17.0671 6.43533C17.0141 6.60784 16.9351 6.64584 16.7501 6.57033C16.1121 6.30383 15.5611 5.90931 15.074 5.4328C14.2475 4.63328 13.5 3.75075 12.568 3.05973C12.349 2.89822 12.13 2.74822 11.9034 2.60522C10.9524 1.68169 12.028 0.923165 12.277 0.833162C12.5375 0.739159 12.3675 0.41615 11.5259 0.42015C10.6844 0.42365 9.91439 0.705658 8.93286 1.08117C8.78935 1.13767 8.63835 1.17867 8.48384 1.21267C7.59332 1.04367 6.66829 1.00617 5.70226 1.11517C3.88321 1.31768 2.43016 2.1777 1.36213 3.64575C0.0790928 5.4103 -0.222916 7.41536 0.146595 9.50642C0.535106 11.7105 1.66014 13.535 3.38869 14.9616C5.18125 16.4406 7.24581 17.1657 9.60138 17.0266C11.0319 16.9441 12.6245 16.7526 14.421 15.2321C14.874 15.4576 15.3496 15.5476 16.1381 15.6151C16.7456 15.6716 17.3306 15.5851 17.7836 15.4911C18.4931 15.3411 18.4441 14.6841 18.1876 14.5636C16.1081 13.595 16.5646 13.9891 16.1496 13.67C17.2061 12.42 18.8202 10.1979 19.3182 7.17235C19.3672 6.83834 19.4297 6.36783 19.4222 6.09732C19.4182 5.93231 19.4562 5.86831 19.6447 5.84931C20.1657 5.78931 20.6712 5.64681 21.1357 5.3913C22.4833 4.65528 23.0268 3.44624 23.1548 1.9972C23.1738 1.77569 23.1508 1.54668 22.9168 1.43018ZM11.1749 14.4736C9.15936 12.889 8.18184 12.3675 7.77832 12.39C7.40081 12.4125 7.46881 12.8445 7.55182 13.126C7.63882 13.404 7.75182 13.5955 7.91033 13.8396C8.01983 14.0011 8.09533 14.2411 7.80083 14.4216C7.15181 14.8231 6.02327 14.2866 5.97027 14.2601C4.65673 13.4865 3.5587 12.4655 2.78467 11.069C2.03715 9.72493 1.60314 8.28289 1.53164 6.74384C1.51264 6.37233 1.62214 6.24082 1.99215 6.17332C2.47916 6.08332 2.98118 6.06432 3.46769 6.13582C5.52476 6.43633 7.27581 7.35586 8.74385 8.8129C9.58188 9.64243 10.2159 10.634 10.8689 11.6025C11.5634 12.631 12.3105 13.611 13.262 14.4146C13.598 14.6961 13.866 14.9101 14.1225 15.0681C13.349 15.1546 12.058 15.1731 11.1749 14.4746L11.1749 14.4736ZM12.141 8.25988C12.141 8.09488 12.273 7.96338 12.439 7.96338C12.4765 7.96338 12.5105 7.97088 12.541 7.98188C12.5825 7.99688 12.6205 8.01938 12.6505 8.05338C12.7035 8.10588 12.7335 8.18088 12.7335 8.25988C12.7335 8.42489 12.6015 8.55639 12.4355 8.55639C12.2695 8.55639 12.141 8.42489 12.141 8.25988ZM15.1415 9.79893C14.949 9.87793 14.7565 9.94544 14.5715 9.95294C14.2845 9.96794 13.9715 9.85143 13.8015 9.70893C13.5375 9.48742 13.3485 9.36342 13.2695 8.97691C13.2355 8.8119 13.2545 8.55639 13.2845 8.40989C13.3525 8.09438 13.277 7.89187 13.0545 7.70787C12.8735 7.55786 12.643 7.51636 12.39 7.51636C12.2955 7.51636 12.209 7.47486 12.1445 7.44136C12.039 7.38886 11.9519 7.25735 12.035 7.09585C12.0615 7.04335 12.19 6.91584 12.22 6.89334C12.5635 6.69784 12.9595 6.76184 13.326 6.90834C13.6655 7.04735 13.9225 7.30236 14.292 7.66287C14.6695 8.09838 14.7375 8.21838 14.9525 8.54539C15.1225 8.8009 15.277 9.06341 15.3831 9.36392C15.4471 9.55142 15.3641 9.70493 15.1415 9.79893Z";

const RUNNING_WHALE_PATH: &str = "M8.844 13.742C8.967 12.328 8.45 10.4 8.45 9.65C8.45 8.94 8.88 8.43 9.6 8.43C11.285 8.43 12.106 8.281 12.685 8.104C13.71 7.791 14.585 6.768 15.055 5.945C15.137 5.803 14.99 5.641 14.829 5.671C13.829 5.86 12.828 5.376 11.827 4.978C10.659 4.514 9.491 4.707 8.935 4.876C8.805 4.915 8.658 4.819 8.636 4.686C8.468 3.643 7.405 2.615 5.498 2.238C4.54 2.048 3.748 1.574 3.347 1.202C3.252 1.113 3.088 1.125 3.03 1.242C2.628 2.059 2.168 3.82 5.248 6.115C5.82 6.494 6.31 6.785 6.574 7.637C6.72 8.104 6.157 9.168 6.061 9.368C5.157 11.27 5.089 12.19 4.926 13.742";

fn running_whale_icon() -> impl IntoView {
    view! { <span class="tm-runningIcon" aria-hidden="true"><svg width="100%" height="100%" viewBox="0 0 16 16" fill="none"><path d=RUNNING_WHALE_PATH stroke="currentColor" stroke-width="1"></path></svg></span> }
}

fn panel_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M13.5 1.5H2.5C1.94772 1.5 1.5 1.94772 1.5 2.5V13.5C1.5 14.0523 1.94772 14.5 2.5 14.5H13.5C14.0523 14.5 14.5 14.0523 14.5 13.5V2.5C14.5 1.94772 14.0523 1.5 13.5 1.5Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M5.5 1.5V14.5" stroke="currentColor"></path></svg> }
}
fn plus_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1.3" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M8 2V14" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M2 8H14" stroke="currentColor"></path></svg> }
}
fn new_chat_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1.3" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M2.37091 11.2501C1.58745 9.89288 1.32067 8.29835 1.61969 6.76006C1.91872 5.22177 2.76342 3.8433 3.99826 2.87846C5.2331 1.91362 6.77494 1.42737 8.33988 1.50925C9.90482 1.59113 11.3875 2.23562 12.5149 3.32406C13.6425 4.41269 14.3387 5.87206 14.4754 7.4334C14.612 8.99474 14.18 10.5529 13.2587 11.8209C12.3375 13.0888 10.9891 13.9813 9.46194 14.3337C8.18691 14.628 6.85895 14.5294 5.64989 14.0605C5.1712 13.8748 4.76962 13.4932 4.26534 13.3967C3.67413 13.2835 2.95257 13.5598 2.03794 14.3337" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M8 5V11" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M5 8H11" stroke="currentColor"></path></svg> }
}
fn search_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M6.58727 11.8586C9.55061 11.8586 11.9529 9.45637 11.9529 6.49304C11.9529 3.5297 9.55061 1.12744 6.58727 1.12744C3.62394 1.12744 1.22168 3.5297 1.22168 6.49304C1.22168 9.45637 3.62394 11.8586 6.58727 11.8586Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M10.2991 10.3933L14.7783 14.8725" stroke="currentColor"></path></svg> }
}
fn project_add_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path d="M5.54492 2.06738C5.91034 2.06754 6.26318 2.20149 6.53711 2.44336L7.94043 3.68164V4.7998C7.71462 4.74105 7.50367 4.63139 7.32617 4.47461L5.87598 3.19238C5.78477 3.11185 5.66658 3.06754 5.54492 3.06738H2.94922C2.67322 3.06738 2.44946 3.29145 2.44922 3.56738V12.4326C2.44927 12.7087 2.67311 12.9326 2.94922 12.9326H12.9326C13.2086 12.9325 13.4326 12.7086 13.4326 12.4326V8.53613H14.4326V12.4326C14.4326 13.2609 13.7609 13.9325 12.9326 13.9326H2.94922C2.12083 13.9326 1.44927 13.261 1.44922 12.4326V3.56738C1.44946 2.73916 2.12094 2.06738 2.94922 2.06738H5.54492Z" fill="currentColor"></path><path vector-effect="non-scaling-stroke" d="M9.75977 4.50208H14.5509" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M12.1492 6.89758L12.1492 2.10642" stroke="currentColor"></path></svg> }
}
fn sliders_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M1.5 5H8.5M11.5 5H14.5M1.5 11H4.5M7.5 11H14.5" stroke="currentColor"></path><circle vector-effect="non-scaling-stroke" cx="10" cy="5" r="1.5" stroke="currentColor"></circle><circle vector-effect="non-scaling-stroke" cx="6" cy="11" r="1.5" stroke="currentColor"></circle></svg> }
}
fn plugin_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="-.5 -.5 17 17" fill="none" stroke-width="1" aria-hidden="true"><path d="M3.16143 6.59068L1.75205 8.00006L3.10619 9.35419L2.39908 10.0613L0.832948 8.49517C0.559581 8.2218 0.559582 7.77831 0.832948 7.50494L2.45432 5.88357L3.16143 6.59068ZM8.49511 15.1671C8.22176 15.4405 7.77826 15.4404 7.50489 15.1671L5.93461 13.5968L6.64172 12.8897L8 14.248L9.40938 12.8386L10.1165 13.5457L8.49511 15.1671ZM15.1671 7.50494C15.4403 7.7782 15.4401 8.22179 15.1671 8.49517L13.652 10.0102L12.9449 9.30309L14.248 8.00006L12.8897 6.64178L13.5968 5.93467L15.1671 7.50494ZM9.35414 3.10624L8 1.7521L6.69696 3.05514L5.98986 2.34803L7.50489 0.833003C7.77828 0.559981 8.22186 0.559752 8.49511 0.833003L10.0612 2.39913L9.35414 3.10624Z" fill="currentColor"></path><circle vector-effect="non-scaling-stroke" cx="8" cy="8" r="1.76221" stroke="currentColor"></circle></svg> }
}
fn clock_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><circle vector-effect="non-scaling-stroke" cx="8" cy="8" r="6.5" stroke="currentColor"></circle><path vector-effect="non-scaling-stroke" d="M8 4V8.5L11 10" stroke="currentColor"></path></svg> }
}
fn apps_add_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1" aria-hidden="true"><rect x="2.25" y="2.25" width="4" height="4" rx="1"></rect><rect x="2.25" y="9.75" width="4" height="4" rx="1"></rect><rect x="9.75" y="9.75" width="4" height="4" rx="1"></rect><path d="M11.75 1.75v5M9.25 4.25h5"></path></svg> }
}
fn agent_preset_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><path d="M6.51867 12.3282C7.29816 12.6011 8.16475 12.6514 9.02269 12.4216C9.57879 12.2726 10.0784 12.0185 10.5087 11.6888C10.7819 12.0555 11.1606 12.3304 11.5913 12.4805C10.9688 13.029 10.2149 13.4478 9.35911 13.6771C8.13946 14.0038 6.90632 13.8971 5.82126 13.4533C6.15821 13.1562 6.4021 12.7652 6.51867 12.3282ZM9.17629 2.89409C11.1101 3.34433 12.739 4.81872 13.2889 6.87043C13.4219 7.3665 13.4811 7.8649 13.4774 8.35466C13.0924 8.13213 12.6422 8.01837 12.1741 8.05276L12.1711 8.05257C12.1539 7.77199 12.109 7.48889 12.0334 7.20684C11.6363 5.72533 10.5048 4.6372 9.13549 4.22844C9.25559 3.87667 9.29214 3.49087 9.22309 3.09892C9.2108 3.02922 9.19451 2.96108 9.17629 2.89409ZM4.7311 3.89107L4.78302 4.11879C4.87648 4.4488 5.04146 4.74263 5.25579 4.98896C3.98078 6.01355 3.35848 7.72904 3.8089 9.41059C3.81828 9.44559 3.82866 9.48025 3.83885 9.51479C3.38217 9.61268 2.98548 9.84137 2.68107 10.1556C2.63414 10.022 2.5897 9.88632 2.55244 9.74726C1.93301 7.43489 2.86717 5.07173 4.71504 3.76697L4.7311 3.89107Z" fill="currentColor"></path><path vector-effect="non-scaling-stroke" d="M7.99136 5.28105C8.87501 5.28105 9.59136 4.56471 9.59136 3.68105C9.59136 2.7974 8.87501 2.08105 7.99136 2.08105C7.1077 2.08105 6.39136 2.7974 6.39136 3.68105C6.39136 4.56471 7.1077 5.28105 7.99136 5.28105Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M3.94009 12.9417C4.82374 12.9417 5.54009 12.2254 5.54009 11.3417C5.54009 10.458 4.82374 9.7417 3.94009 9.7417C3.05643 9.7417 2.34009 10.458 2.34009 11.3417C2.34009 12.2254 3.05643 12.9417 3.94009 12.9417Z" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M12.0851 12.9417C12.9688 12.9417 13.6851 12.2254 13.6851 11.3417C13.6851 10.458 12.9688 9.7417 12.0851 9.7417C11.2015 9.7417 10.4851 10.458 10.4851 11.3417C10.4851 12.2254 11.2015 12.9417 12.0851 12.9417Z" stroke="currentColor"></path></svg> }
}
fn workspace_write_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1.3" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M14 6.68994V4L9.40444 2.14859C8.49914 1.80919 7.50155 1.80917 6.59624 2.14853L2 4V7.11961C2 11.6089 5.44423 13.5975 8.00035 14.5779C8.404 14.4231 8.8303 14.2432 9.264 14.035" stroke="currentColor" stroke-linejoin="round"></path><path vector-effect="non-scaling-stroke" d="M5.5 6.5H10.5M5.5 10H8.5" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M10.37865 13.47795L14.23015 8.23882M12.5 13H15.5" stroke="currentColor"></path></svg> }
}
fn data_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="none" stroke-width="1" aria-hidden="true"><ellipse vector-effect="non-scaling-stroke" cx="7" cy="4" rx="5.5" ry="2" stroke="currentColor"></ellipse><path vector-effect="non-scaling-stroke" d="M1.5 4V12C1.5 13.1 4 14 7 14H8.5M12.5 4V8M1.5 8C1.5 9.1 4 10 7 10H8.5" stroke="currentColor"></path><path vector-effect="non-scaling-stroke" d="M12.8936 10.0361L13.2061 10.5566C13.2296 10.5959 13.2651 10.6562 13.3027 10.707C13.3469 10.7666 13.4148 10.8431 13.5195 10.9023C13.6244 10.9617 13.725 10.9801 13.7988 10.9873C13.8619 10.9934 13.9318 10.9932 13.9775 10.9932H14.6162L14.8896 11.4502L14.5947 11.9443C14.5698 11.9859 14.5312 12.0483 14.5029 12.1084C14.4781 12.1611 14.4514 12.2312 14.4395 12.3164L14.4326 12.4072L14.4395 12.4971C14.4514 12.5825 14.4781 12.6532 14.5029 12.7061C14.5312 12.7661 14.5689 12.8287 14.5938 12.8701L14.8896 13.3633L14.6162 13.8213H13.9775C13.9318 13.8213 13.8619 13.821 13.7988 13.8271C13.7433 13.8326 13.6728 13.8442 13.5967 13.875L13.5195 13.9121C13.4148 13.9714 13.3469 14.0478 13.3027 14.1074C13.265 14.1583 13.2296 14.2186 13.2061 14.2578L12.8936 14.7783H12.3115L11.999 14.2578C11.9755 14.2186 11.9401 14.1583 11.9023 14.1074C11.8693 14.0628 11.823 14.0083 11.7578 13.959L11.6855 13.9121L11.6074 13.875C11.5316 13.8445 11.4615 13.8325 11.4062 13.8271C11.3432 13.821 11.2733 13.8213 11.2275 13.8213H10.5889L10.3135 13.3633L10.6104 12.8701C10.6352 12.8287 10.6739 12.7661 10.7021 12.7061C10.7352 12.6357 10.7724 12.534 10.7725 12.4072C10.7724 12.2804 10.7352 12.1788 10.7021 12.1084C10.6739 12.0483 10.6353 11.9859 10.6104 11.9443L10.3135 11.4502L10.5889 10.9932H11.2275C11.2733 10.9932 11.3432 10.9934 11.4062 10.9873C11.4801 10.9801 11.5808 10.9616 11.6855 10.9023C11.7903 10.843 11.8582 10.7666 11.9023 10.707C11.94 10.6562 11.9755 10.5959 11.999 10.5566L12.3115 10.0361H12.8936Z" stroke="currentColor" stroke-miterlimit="10"></path></svg> }
}
fn more_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="3" cy="8" r="1.2"></circle><circle cx="8" cy="8" r="1.2"></circle><circle cx="13" cy="8" r="1.2"></circle></svg> }
}
fn chevron_icon(size: u32) -> impl IntoView {
    view! { <svg width=size height=size viewBox="1 1 14 14" fill="none" stroke-width="1" aria-hidden="true"><path vector-effect="non-scaling-stroke" d="M4 6L7.29289 9.29289C7.68342 9.68342 8.31658 9.68342 8.70711 9.29289L12 6" stroke="currentColor"></path></svg> }
}
fn state_dot(state: &'static str) -> impl IntoView {
    if state == "ongoing" {
        view! { <svg class="sd-spinner" data-state="ongoing" width="14" height="14" viewBox="0 0 24 24" aria-hidden="true"><g class="sd-spinnerMotion"><circle class="sd-spinnerTrack" cx="12" cy="12" r="9.5"></circle><circle class="sd-spinnerArc" cx="12" cy="12" r="9.5"></circle></g></svg> }.into_any()
    } else {
        view! { <span class="sd-dot" data-state=state aria-hidden="true"></span> }.into_any()
    }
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspaceRow {
    id: String,
    title: String,
    path: String,
}

fn workspace_label(row: &WorkspaceRow) -> String {
    if row.title == "default-workspace" {
        return "Default workspace".to_owned();
    }
    if !row.title.is_empty() {
        return row.title.clone();
    }
    row.path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(row.path.as_str())
        .to_owned()
}

async fn unary_call(endpoint: &str, args: Value) -> Result<Value, String> {
    let body = json!({
        "type": "client-request",
        "rpcId": format!("browser-{}", Uuid::new_v4()),
        "method": endpoint,
        "payload": { "args": args },
    })
    .to_string();
    let response = Request::post(&format!("/api/{endpoint}"))
        .header("content-type", "application/json")
        .body(body)
        .map_err(|error| error.to_string())?
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let text = response.text().await.map_err(|error| error.to_string())?;
    let envelope: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let result = envelope
        .get("result")
        .ok_or_else(|| "server response omitted result".to_owned())?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    } else {
        Err(result
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("Remote invocation failed")
            .to_owned())
    }
}

fn parse_workspace(value: &Value) -> Option<WorkspaceRow> {
    let workspace = value.get("workspace")?;
    let id = workspace.get("workspaceId")?.as_str()?.to_owned();
    let path = workspace.get("path")?.as_str()?.to_owned();
    let title = workspace
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Some(WorkspaceRow { id, title, path })
}

const COPY_JSON: &str = include_str!("shell_copy.json");
const MAX_WORKSPACES: usize = 256;
const MAX_MODEL_ROWS: usize = 256;
const MAX_PRESETS: usize = 128;
const MAX_DIRECTORY_ENTRIES: usize = 512;
const MAX_SESSION_ROWS: usize = 256;
const MAX_TRANSCRIPT_MESSAGES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionRow {
    id: String,
    title: String,
    cwd: Option<String>,
    blank: bool,
    running: bool,
    updated_at: u64,
    parent_session_id: Option<String>,
    origin_subagent: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TranscriptMessage {
    role: String,
    text: String,
    time: u64,
    usage: Option<(u64, u64, u64)>,
    duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModelRow {
    provider: String,
    model: String,
    label: String,
    group: String,
    effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PresetRow {
    id: String,
    label: String,
    description: Option<String>,
    is_default: bool,
    broken: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PermissionRow {
    value: String,
    label: String,
    description: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DirectoryEntry {
    name: String,
    path: String,
    hidden: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DirectoryListing {
    path: String,
    crumbs: Vec<DirectoryEntry>,
    entries: Vec<DirectoryEntry>,
    truncated: bool,
}

#[derive(Clone, Copy)]
struct ShellState {
    draft: RwSignal<String>,
    workspaces: RwSignal<Vec<WorkspaceRow>>,
    selected_workspace: RwSignal<Option<String>>,
    active_menu: RwSignal<Option<&'static str>>,
    session_id: RwSignal<Option<String>>,
    sessions: RwSignal<Vec<SessionRow>>,
    transcript: RwSignal<Vec<TranscriptMessage>>,
    connection_error: RwSignal<Option<String>>,
    notice: RwSignal<Option<String>>,
    models: RwSignal<Vec<ModelRow>>,
    selected_model: RwSignal<Option<(String, String)>>,
    permissions: RwSignal<Vec<PermissionRow>>,
    current_permission: RwSignal<String>,
    presets: RwSignal<Vec<PresetRow>>,
    selected_preset: RwSignal<String>,
    sending: RwSignal<bool>,
    running_since: RwSignal<Option<i64>>,
    running_now: RwSignal<i64>,
    follow_generation: RwSignal<u64>,
    locale: RwSignal<String>,
}

fn copy_value(locale: &str, key: &str) -> String {
    static COPY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let copy = COPY.get_or_init(|| serde_json::from_str(COPY_JSON).unwrap_or_else(|_| json!({})));
    let Some((namespace, item)) = key.split_once(':') else {
        return key.to_owned();
    };
    copy.get(namespace)
        .and_then(|entries| entries.get(item))
        .and_then(|translations| translations.get(locale).or_else(|| translations.get("en")))
        .and_then(Value::as_str)
        .unwrap_or(key)
        .to_owned()
}

fn supported_locale(tag: &str) -> Option<String> {
    let normalized = tag.trim().replace('_', "-").to_ascii_lowercase();
    for candidate in ["zh", "ja", "es", "fr", "de", "ru", "pt", "en"] {
        if normalized == candidate || normalized.starts_with(&format!("{candidate}-")) {
            return Some(candidate.to_owned());
        }
    }
    None
}

fn detect_locale() -> String {
    let Some(window) = web_sys::window() else {
        return "en".to_owned();
    };
    let navigator = window.navigator();
    if let Ok(languages) =
        js_sys::Reflect::get(&navigator, &wasm_bindgen::JsValue::from_str("languages"))
    {
        if let Ok(array) = languages.dyn_into::<js_sys::Array>() {
            for value in array.iter() {
                if let Some(tag) = value.as_string().and_then(|tag| supported_locale(&tag)) {
                    return tag;
                }
            }
        }
    }
    navigator
        .language()
        .and_then(|tag| supported_locale(&tag))
        .unwrap_or_else(|| "en".to_owned())
}

fn permission_label(value: &str, locale: &str) -> String {
    match value {
        "read-only" => copy_value(locale, "permission.access:preset.readOnly"),
        "workspace-write" => copy_value(locale, "permission.access:preset.workspaceWrite"),
        "danger-full-access" => copy_value(locale, "permission.access:preset.fullAccess"),
        "auto-review" => copy_value(locale, "permission.access:auto.label"),
        other => other.to_owned(),
    }
}

fn workspace_label_copy(row: &WorkspaceRow, locale: &str) -> String {
    if row.title == "default-workspace" {
        copy_value(locale, "common:workspace.defaultName")
    } else {
        workspace_label(row)
    }
}

fn preset_name_copy(id: &str, declared: &str, locale: &str) -> String {
    match id {
        "standard" => copy_value(locale, "settings.agentPreset:presetStandardName"),
        "ptc" => copy_value(locale, "settings.agentPreset:presetPtcName"),
        "minimal" => copy_value(locale, "settings.agentPreset:presetMinimalName"),
        "cordis" => copy_value(locale, "settings.agentPreset:presetCordisName"),
        _ => declared.to_owned(),
    }
}

fn preset_description_copy(id: &str, declared: Option<String>, locale: &str) -> String {
    let key = match id {
        "standard" => Some("settings.agentPreset:presetStandardDescription"),
        "ptc" => Some("settings.agentPreset:presetPtcDescription"),
        "minimal" => Some("settings.agentPreset:presetMinimalDescription"),
        "cordis" => Some("settings.agentPreset:presetCordisDescription"),
        _ => None,
    };
    key.map(|key| copy_value(locale, key))
        .or(declared)
        .unwrap_or_else(|| copy_value(locale, "settings.agentPreset:noDescription"))
}

fn parse_session_rows(value: &Value) -> Vec<SessionRow> {
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| value.as_array());
    let mut rows = Vec::new();
    for item in items.into_iter().flatten().take(MAX_SESSION_ROWS) {
        let Some(id) = item.get("sessionId").and_then(Value::as_str) else {
            continue;
        };
        let values = item
            .get("projections")
            .and_then(|projections| projections.get("values"));
        let projected_title = values
            .and_then(|values| values.get("title"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let cwd = item
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|cwd| !cwd.is_empty())
            .map(str::to_owned);
        rows.push(SessionRow {
            id: id.to_owned(),
            title: projected_title,
            cwd,
            blank: item.get("blank").and_then(Value::as_bool).unwrap_or(false),
            running: item
                .get("running")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            updated_at: item
                .get("updatedAt")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            parent_session_id: item
                .get("parentSessionId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            origin_subagent: item.get("origin").and_then(Value::as_str) == Some("subagent"),
        });
    }
    rows
}

fn path_basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
}

fn session_display_title(row: &SessionRow, locale: &str) -> String {
    if row.blank {
        return copy_value(locale, "workspace:session.new");
    }
    if !row.title.is_empty() {
        return row.title.clone();
    }
    if let Some(cwd) = row.cwd.as_deref() {
        let basename = path_basename(cwd);
        if !basename.is_empty() {
            return basename.to_owned();
        }
    }
    copy_value(locale, "workspace:session.untitled")
}

fn relative_time_label(updated_at: u64, locale: &str) -> String {
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 3_600_000;
    const DAY: u64 = 86_400_000;
    let now = js_sys::Date::now() as u64;
    let diff = now.saturating_sub(updated_at);
    let (unit, n) = if diff < MINUTE {
        ("now", 0)
    } else if diff < HOUR {
        ("minutes", diff / MINUTE)
    } else if diff < DAY {
        ("hours", diff / HOUR)
    } else if diff < 30 * DAY {
        ("days", diff / DAY)
    } else if diff < 365 * DAY {
        ("months", diff / (30 * DAY))
    } else {
        ("years", diff / (365 * DAY))
    };
    copy_value(locale, &format!("workspace:time.{unit}")).replace("{n}", &n.to_string())
}

fn session_matches_workspace(row: &SessionRow, workspace: &WorkspaceRow) -> bool {
    row.cwd.as_deref() == Some(workspace.path.as_str())
}

fn upsert_session_rows(rows: &mut Vec<SessionRow>, incoming: Vec<SessionRow>) {
    rows.clear();
    rows.extend(incoming.into_iter().take(MAX_SESSION_ROWS));
}

async fn refresh_sessions(state: ShellState) {
    if let Ok(value) = unary_call("session/list", json!({})).await {
        state
            .sessions
            .update(|rows| upsert_session_rows(rows, parse_session_rows(&value)));
    }
}

fn parse_model_catalog(value: &Value) -> Vec<ModelRow> {
    let mut rows = Vec::new();
    for group in value
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let group_name = group
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let provider = group
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        for model in group
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if rows.len() >= MAX_MODEL_ROWS {
                return rows;
            }
            let id = model
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let name = model
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_owned();
            let effort = model
                .get("reasoning")
                .and_then(|reasoning| reasoning.get("defaultEffort"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if !provider.is_empty() && !id.is_empty() {
                rows.push(ModelRow {
                    provider: provider.clone(),
                    model: id,
                    label: name,
                    group: group_name.clone(),
                    effort,
                });
            }
        }
    }
    rows
}

fn parse_presets(value: &Value) -> Vec<PresetRow> {
    value
        .get("presets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_PRESETS)
        .filter_map(|preset| {
            let id = preset.get("id")?.as_str()?.to_owned();
            Some(PresetRow {
                label: preset
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned(),
                description: preset
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                is_default: preset
                    .get("isDefault")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                broken: preset
                    .get("broken")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                id,
            })
        })
        .collect()
}

fn parse_permissions(value: &Value, locale: &str) -> Vec<PermissionRow> {
    value
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(|option| {
            let value = option.get("value")?.as_str()?.to_owned();
            Some(PermissionRow {
                label: permission_label(&value, locale),
                description: option
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                value,
            })
        })
        .collect()
}

fn parse_directory_listing(value: &Value) -> Option<DirectoryListing> {
    let path = value.get("path")?.as_str()?.to_owned();
    let parse_entries = |name: &str, cap: usize| {
        value
            .get(name)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(cap)
            .filter_map(|entry| {
                Some(DirectoryEntry {
                    name: entry.get("name")?.as_str()?.to_owned(),
                    path: entry.get("path")?.as_str()?.to_owned(),
                    hidden: entry
                        .get("hidden")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect::<Vec<_>>()
    };
    Some(DirectoryListing {
        path,
        crumbs: parse_entries("crumbs", 64),
        entries: parse_entries("entries", MAX_DIRECTORY_ENTRIES),
        truncated: value
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

async fn create_session(state: ShellState, workspace_id: Option<String>) {
    refresh_sessions(state).await;
    let preset = state.selected_preset.get_untracked();
    let workspace_id_for_rows = workspace_id.clone();
    let workspace_path = workspace_id_for_rows.as_deref().and_then(|id| {
        state
            .workspaces
            .get_untracked()
            .into_iter()
            .find(|row| row.id == id)
            .map(|row| row.path)
    });
    let reusable_blank = workspace_path.and_then(|path| {
        state
            .sessions
            .get_untracked()
            .into_iter()
            .find(|row| row.blank && row.cwd.as_deref() == Some(path.as_str()))
            .map(|row| row.id)
    });
    let mut request = json!({});
    if let Some(session_id) = reusable_blank {
        request["sessionId"] = json!(session_id);
    }
    if let Some(workspace_id) = workspace_id {
        request["workspaceId"] = json!(workspace_id);
    }
    if preset != "standard" {
        request["agentPreset"] = json!(preset);
    }
    match unary_call("session/create", json!({"request": request})).await {
        Ok(value) => {
            if let Some(id) = value.get("sessionId").and_then(Value::as_str) {
                select_session(state, id.to_owned());
                state.connection_error.set(None);
                refresh_sessions(state).await;
            }
        }
        Err(error) => state
            .connection_error
            .set(Some(format!("session/create: {error}"))),
    }
}

fn transcript_text(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            (part.get("type").and_then(Value::as_str) == Some("text"))
                .then(|| part.get("text").and_then(Value::as_str).unwrap_or_default())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_transcript(value: &Value) -> Vec<TranscriptMessage> {
    let mut messages = Vec::new();
    let records = value
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut turn_times = std::collections::HashMap::<u64, (Option<u64>, Option<u64>)>::new();
    for record in &records {
        let Some(event) = record.get("event") else {
            continue;
        };
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let data = event.get("data").cloned().unwrap_or(Value::Null);
        let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(1);
        let time = event
            .get("time")
            .and_then(Value::as_u64)
            .unwrap_or_default();
        let entry = turn_times.entry(turn).or_default();
        if kind == "turn/start" {
            entry.0 = Some(time);
        }
        if kind == "turn/end" {
            entry.1 = Some(time);
        }
    }
    for record in &records {
        let Some(event) = record.get("event") else {
            continue;
        };
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let data = event.get("data").cloned().unwrap_or(Value::Null);
        let role = match event_type {
            "user/message" => {
                let source_kind = data
                    .get("source")
                    .and_then(|source| source.get("kind"))
                    .and_then(Value::as_str);
                if source_kind != Some("user") && source_kind != Some("retry") {
                    continue;
                }
                "user"
            }
            "assistant/message" => "assistant",
            _ => continue,
        };
        let message_data = if event_type == "assistant/message" {
            data.get("message").unwrap_or(&data)
        } else {
            &data
        };
        let text = transcript_text(message_data.get("content").unwrap_or(&Value::Null));
        if text.trim().is_empty() {
            continue;
        }
        if messages.len() >= MAX_TRANSCRIPT_MESSAGES {
            messages.remove(0);
        }
        let usage = data.get("usage").and_then(|usage| {
            Some((
                usage
                    .get("inputTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                usage
                    .get("outputTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                usage
                    .get("totalTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            ))
        });
        let turn = data.get("turn").and_then(Value::as_u64).unwrap_or(1);
        let duration_ms = turn_times.get(&turn).and_then(|(start, end)| {
            start
                .zip(*end)
                .map(|(start, end)| end.saturating_sub(start).max(1000))
        });
        messages.push(TranscriptMessage {
            role: role.to_owned(),
            text,
            time: event
                .get("time")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            usage,
            duration_ms,
        });
    }
    messages
}

fn browser_now_ms() -> i64 {
    js_sys::Date::now() as i64
}

fn open_turn_start(records: &[Value]) -> Option<i64> {
    let mut running = None;
    for record in records {
        let Some(event) = record.get("event") else {
            continue;
        };
        match event.get("type").and_then(Value::as_str) {
            Some("turn/start") => {
                running = Some(
                    event
                        .get("time")
                        .and_then(Value::as_i64)
                        .unwrap_or_default(),
                )
            }
            Some("turn/end") => running = None,
            _ => {}
        }
    }
    running
}

fn transcript_with_live(records: &[Value], live_text: &str) -> Vec<TranscriptMessage> {
    let mut messages = parse_transcript(&json!({ "records": records }));
    if !live_text.trim().is_empty() {
        messages.push(TranscriptMessage {
            role: "assistant".to_owned(),
            text: live_text.to_owned(),
            time: browser_now_ms().max(0) as u64,
            usage: None,
            duration_ms: None,
        });
    }
    messages
}

fn append_live_stream_text(live_text: &mut String, chunk: &Value) {
    if chunk.get("type").and_then(Value::as_str) == Some("text-delta")
        && let Some(text) = chunk.get("text").and_then(Value::as_str)
    {
        live_text.push_str(text);
    }
}

fn install_assistant_baseline(live_text: &mut String, baseline: Option<&Value>) {
    live_text.clear();
    let Some(attempt) = baseline.and_then(|value| value.get("activeAttempt")) else {
        return;
    };
    let Some(records) = attempt.get("stream").and_then(Value::as_array) else {
        return;
    };
    for record in records {
        match record.get("type").and_then(Value::as_str) {
            Some("text-chunks") => {
                if let Some(texts) = record.get("texts").and_then(Value::as_array) {
                    for text in texts.iter().filter_map(Value::as_str) {
                        live_text.push_str(text);
                    }
                }
            }
            Some("chunk") => {
                if let Some(chunk) = record.get("chunk") {
                    append_live_stream_text(live_text, chunk);
                }
            }
            _ => {}
        }
    }
}

fn apply_follow_frame(
    state: ShellState,
    frame: &Value,
    records: &mut Vec<Value>,
    cursor: &mut i64,
    live_text: &mut String,
) {
    match frame.get("type").and_then(Value::as_str) {
        Some("snapshot") => {
            records.clear();
            if let Some(snapshot_records) = frame.get("records").and_then(Value::as_array) {
                records.extend(snapshot_records.iter().cloned());
            }
            *cursor = frame.get("cursor").and_then(Value::as_i64).unwrap_or(-1);
            install_assistant_baseline(live_text, frame.get("assistantStream"));
            state.running_since.set(open_turn_start(records));
            state
                .transcript
                .set(transcript_with_live(records.as_slice(), live_text));
        }
        Some("event") => {
            let Some(event) = frame.get("event") else {
                return;
            };
            let seq = event.get("seq").and_then(Value::as_i64).unwrap_or(-1);
            if seq <= *cursor {
                return;
            }
            *cursor = seq;
            records.push(json!({ "type": "event", "event": event }));
            if records.len() > MAX_TRANSCRIPT_MESSAGES {
                records.remove(0);
            }
            if event.get("type").and_then(Value::as_str) == Some("assistant/message") {
                live_text.clear();
            }
            match event.get("type").and_then(Value::as_str) {
                Some("turn/start") => state.running_since.set(Some(
                    event
                        .get("time")
                        .and_then(Value::as_i64)
                        .unwrap_or_default(),
                )),
                Some("turn/end") => state.running_since.set(None),
                _ => {}
            }
            state
                .transcript
                .set(transcript_with_live(records.as_slice(), live_text));
        }
        Some("assistant-stream") => {
            let Some(stream_frame) = frame.get("frame") else {
                return;
            };
            match stream_frame.get("type").and_then(Value::as_str) {
                Some("start") => live_text.clear(),
                Some("chunk") => {
                    if let Some(chunk) = stream_frame.get("chunk") {
                        append_live_stream_text(live_text, chunk);
                    }
                }
                Some("end") => live_text.clear(),
                _ => {}
            }
            state
                .transcript
                .set(transcript_with_live(records.as_slice(), live_text));
        }
        _ => {}
    }
}

thread_local! {
    static SESSION_FOLLOW_MUX: std::cell::RefCell<Option<BrowserWebSocketMux>> =
        const { std::cell::RefCell::new(None) };
}

fn close_session_follow(state: ShellState) {
    state
        .follow_generation
        .update(|generation| *generation += 1);
    if let Some(mux) = SESSION_FOLLOW_MUX.with(|slot| slot.borrow_mut().take()) {
        mux.close();
    }
    state.running_since.set(None);
}

fn spawn_session_follow(state: ShellState, session_id: String) {
    close_session_follow(state);
    state.transcript.set(Vec::new());
    let generation = state.follow_generation.get_untracked();
    wasm_bindgen_futures::spawn_local(async move {
        let mux = match BrowserWebSocketMux::current_origin(true) {
            Ok(mux) => mux,
            Err(error) => {
                state
                    .connection_error
                    .set(Some(format!("session/follow: {error}")));
                return;
            }
        };
        if state.follow_generation.get_untracked() == generation {
            SESSION_FOLLOW_MUX.with(|slot| *slot.borrow_mut() = Some(mux.clone()));
        }
        let mut records = Vec::new();
        let mut cursor = -1;
        let mut live_text = String::new();
        while state.follow_generation.get_untracked() == generation {
            let request = json!({
                "address": {"kind":"session","sessionId":session_id},
                "activate": true,
                "assistantStream": true,
                "maxMessages": MAX_TRANSCRIPT_MESSAGES,
            });
            let mut stream = match mux
                .open("session/follow", json!({ "args": { "request": request } }))
                .await
            {
                Ok(stream) => stream,
                Err(error) => {
                    if state.follow_generation.get_untracked() != generation {
                        break;
                    }
                    state
                        .connection_error
                        .set(Some(format!("session/follow: {error}")));
                    mux.reconnect();
                    gloo_timers::future::TimeoutFuture::new(500).await;
                    continue;
                }
            };
            state.connection_error.set(None);
            loop {
                if state.follow_generation.get_untracked() != generation {
                    break;
                }
                match stream.next().await {
                    Ok(Some(Some(frame))) => {
                        if state.follow_generation.get_untracked() == generation {
                            apply_follow_frame(
                                state,
                                &frame,
                                &mut records,
                                &mut cursor,
                                &mut live_text,
                            );
                        }
                    }
                    Ok(Some(None)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            stream.cancel();
            if state.follow_generation.get_untracked() != generation {
                break;
            }
            mux.reconnect();
            gloo_timers::future::TimeoutFuture::new(500).await;
        }
        mux.close();
        if state.follow_generation.get_untracked() == generation {
            SESSION_FOLLOW_MUX.with(|slot| *slot.borrow_mut() = None);
        }
    });
}

fn select_session(state: ShellState, session_id: String) {
    state.session_id.set(Some(session_id.clone()));
    spawn_session_follow(state, session_id);
}

async fn send_prompt(state: ShellState) {
    let text = state.draft.get_untracked().trim().to_owned();
    let Some(session_id) = state.session_id.get_untracked() else {
        state
            .notice
            .set(Some("Session is not connected yet".to_owned()));
        return;
    };
    if text.is_empty() || state.sending.get_untracked() {
        return;
    }
    state.sending.set(true);
    let request = json!({
        "requestId": Uuid::new_v4().to_string(),
        "sessionId": session_id,
        "mode": "queue",
        "content": [{"type":"text","text":text}],
    });
    let result = unary_call("session/prompt", json!({"request": request})).await;
    match result {
        Ok(_) => {
            state.draft.set(String::new());
            if let Some(element) = web_sys::window()
                .and_then(|window| window.document())
                .and_then(|document| {
                    document
                        .query_selector("[data-composer-input]")
                        .ok()
                        .flatten()
                })
            {
                element.set_text_content(Some(""));
            }
            state.notice.set(None);
            refresh_sessions(state).await;
        }
        Err(error) => state.notice.set(Some(format!("Prompt failed: {error}"))),
    }
    state.sending.set(false);
}

async fn load_directory_signal(
    browse: RwSignal<Option<DirectoryListing>>,
    browse_error: RwSignal<Option<String>>,
    path: Option<String>,
) {
    let args = path
        .map(|path| json!({"path":path}))
        .unwrap_or_else(|| json!({}));
    match unary_call("directoryPicker/list", args).await {
        Ok(value) => {
            browse.set(parse_directory_listing(&value));
            browse_error.set(None);
        }
        Err(error) => browse_error.set(Some(error)),
    }
}

fn spawn_workspace_adopt(state: ShellState, path: String) {
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(value) = unary_call("workspace/create", json!({"request":{"path":path}})).await {
            if let Some(row) = parse_workspace(&value) {
                state.selected_workspace.set(Some(row.id.clone()));
                state.workspaces.update(|rows| {
                    if !rows.iter().any(|existing| existing.id == row.id)
                        && rows.len() < MAX_WORKSPACES
                    {
                        rows.push(row.clone());
                    }
                });
                create_session(state, Some(row.id)).await;
            }
        }
    });
    state.active_menu.set(None);
}

#[component]
fn WorkspaceSection(row: WorkspaceRow, state: ShellState) -> impl IntoView {
    let locale = state.locale;
    let project_row = row.clone();
    view! {
      <section class="wbb-groupSection">
        <div class="wr-projectRow" role="treeitem" aria-expanded="true" tabindex="0" on:click=move |_| {
            state.selected_workspace.set(Some(project_row.id.clone()));
            wasm_bindgen_futures::spawn_local(create_session(state, Some(project_row.id.clone())));
        }><span class="wr-slot wr-folder wr-folderActive">{folder_icon(16)}</span><span class="wr-slot wr-chevron"></span><span class="wr-projectText"><span class="wr-title">{workspace_label_copy(&row, &locale.get_untracked())}</span></span><span class="wr-rowActions"></span></div>
        {move || {
          let workspace = row.clone();
          let mut sessions = state.sessions.get().into_iter()
            .filter(|session| !session.origin_subagent && session_matches_workspace(session, &workspace))
            .filter(|session| !session.blank || state.session_id.get().as_deref() == Some(session.id.as_str()))
            .collect::<Vec<_>>();
          if sessions.is_empty() {
            sessions.push(SessionRow {
              id: state.session_id.get().unwrap_or_default(),
              title: String::new(),
              cwd: Some(workspace.path.clone()),
              blank: true,
              running: false,
              updated_at: 0,
              parent_session_id: None,
              origin_subagent: false,
            });
          }
          sessions.into_iter().map(|session| {
            let aria_session = session.id.clone();
            let click_session = session.id.clone();
            let selected_id = session.id.clone();
            let key_session = session.id.clone();
            let row_key = session.id.clone();
            let title_session = session.clone();
            let blank = session.blank;
            let running = session.running;
            let updated_at = session.updated_at;
            view! {
              <div class=move || if state.session_id.get().as_deref() == Some(selected_id.as_str()) { "wr-sessionRow wr-selected" } else { "wr-sessionRow" }
                data-row-key=format!("session:{row_key}") role="treeitem" aria-selected=move || (state.session_id.get().as_deref() == Some(aria_session.as_str())).to_string() tabindex="0"
                on:click=move |_| {
                  if !click_session.is_empty() {
                    select_session(state, click_session.clone());
                  }
                }
                on:keydown=move |event| {
                  if (event.key() == "Enter" || event.key() == " ") && !key_session.is_empty() {
                    event.prevent_default();
                    select_session(state, key_session.clone());
                  }
                }>
                <span class="wr-slot">{running.then(|| state_dot("ongoing"))}</span>
                <span class="wr-title">{move || session_display_title(&title_session, &locale.get())}</span>
                {(!blank).then(|| view! {
                  <span class="wr-rowResting"><span class="wr-time wr-timestamp">{move || relative_time_label(updated_at, &locale.get())}</span></span>
                  <span class="wr-rowActions" on:click=move |event| event.stop_propagation()><button type="button" class="wr-iconButton" aria-label=move || copy_value(&locale.get(), "workspace:actions.session.aria")>{more_icon(14)}</button></span>
                })}
              </div>
            }
          }).collect_view()
        }}
      </section>
    }
}

#[component]
fn DirectoryBrowserDialog(
    state: ShellState,
    browse: RwSignal<Option<DirectoryListing>>,
    browse_error: RwSignal<Option<String>>,
) -> impl IntoView {
    let child = RwSignal::new(None::<DirectoryListing>);
    let selected_path = RwSignal::new(None::<String>);
    let show_hidden = RwSignal::new(false);
    let create_open = RwSignal::new(false);
    let create_name = RwSignal::new(String::new());
    let create_error = RwSignal::new(None::<String>);
    let locale = state.locale;
    view! {
      {move || browse.get().map(|listing| {
        let current_path = listing.path.clone();
        let create_in_label = copy_value(&locale.get_untracked(), "directory-browser:browser.createIn").replace("{name}", path_basename(&current_path));
        let crumbs = listing.crumbs.clone();
        let entries = listing.entries.clone();
        let truncated = listing.truncated;
        view! {
          <div class="dp-mask" data-modal-root>
            <div class="dp-dialog" role="dialog" aria-modal="true" aria-label=move || copy_value(&locale.get(), "directory-browser:browser.title") on:keydown=move |event| {
              if event.key() == "Escape" {
                browse.set(None);
                child.set(None);
                selected_path.set(None);
              }
            }>
              <div class="dp-header">
                <h2 class="dp-title">{move || copy_value(&locale.get(), "directory-browser:browser.title")}</h2>
                <div class="dp-crumbBar"><div class="dp-crumbTrail">
                  {crumbs.into_iter().map(|crumb| {
                    let path = crumb.path.clone();
                    view! { <span class="dp-crumbSeat"><button type="button" class="dp-crumb" on:click=move |_| {
                      child.set(None);
                      selected_path.set(None);
                      wasm_bindgen_futures::spawn_local(load_directory_signal(browse, browse_error, Some(path.clone())));
                    }>{crumb.name.clone()}</button><span class="dp-crumbChevron">{chevron_icon(12)}</span></span> }
                  }).collect_view()}
                </div><span class="dp-crumbEditZone" aria-label=move || copy_value(&locale.get(), "directory-browser:browser.editPath")></span></div>
              </div>
              <div class="dp-content"><div class="dp-millerRow">
                <div class="dp-column" role="list">
                  {entries.into_iter().filter(|entry| show_hidden.get() || !entry.hidden).map(|entry| {
                    let entry_path = entry.path.clone();
                    let row_path = entry.path.clone();
                    view! { <span role="listitem" class="dp-rowSeat"><button type="button" class=move || if selected_path.get().as_deref() == Some(row_path.as_str()) { "dp-row dp-rowSelected" } else { "dp-row" } aria-current=move || (selected_path.get().as_deref() == Some(entry_path.as_str())).then_some("true") on:click=move |_| {
                      selected_path.set(Some(entry.path.clone()));
                      child.set(None);
                      let child_path = entry.path.clone();
                      wasm_bindgen_futures::spawn_local(async move {
                        if let Ok(value) = unary_call("directoryPicker/list", json!({"path":child_path})).await {
                          child.set(parse_directory_listing(&value));
                        }
                      });
                    }><span class="dp-rowIcon">{folder_icon(16)}</span><span class="dp-rowName">{entry.name.clone()}</span><span class="dp-rowChevron">{chevron_icon(12)}</span></button></span> }
                  }).collect_view()}
                </div>
                {move || child.get().map(|child_listing| view! {
                  <><span class="dp-divider"></span><div class="dp-column" role="list">
                    {child_listing.entries.into_iter().filter(|entry| show_hidden.get() || !entry.hidden).map(|entry| view! {
                      <span role="listitem" class="dp-rowSeat"><button type="button" class="dp-row"><span class="dp-rowIcon">{folder_icon(16)}</span><span class="dp-rowName">{entry.name.clone()}</span><span class="dp-rowChevron">{chevron_icon(12)}</span></button></span>
                    }).collect_view()}
                  </div></>
                })}
              </div>
              {truncated.then(|| view! { <div class="dp-status">{move || copy_value(&locale.get(), "directory-browser:browser.truncated")}</div> })}
              {move || browse_error.get().map(|error| view! { <div class="dp-error" role="alert">{error}</div> })}
              </div>
              <div class="dp-footerBar">
                <button type="button" class="dsh-button dp-newFolder" on:click=move |_| {
                  create_name.set(String::new());
                  create_error.set(None);
                  create_open.set(true);
                }>{plus_icon(14)}{move || copy_value(&locale.get(), "directory-browser:browser.newFolder")}</button>
                <button type="button" class=move || if show_hidden.get() { "dp-showHidden dp-showHiddenActive" } else { "dp-showHidden" } aria-pressed=move || show_hidden.get().to_string() on:click=move |_| show_hidden.update(|value| *value = !*value)>{move || copy_value(&locale.get(), "directory-browser:browser.showHidden")}{show_hidden.get().then(|| view!{<span class="dp-check">{"✓"}</span>})}</button>
                <span class="dp-footerGap"></span>
                <button type="button" class="dsh-button dp-footerAction" on:click=move |_| {
                  browse.set(None);
                  child.set(None);
                  selected_path.set(None);
                }>{move || copy_value(&locale.get(), "directory-browser:browser.cancel")}</button>
                <button type="button" class="dsh-button dsh-buttonPrimary dp-footerAction" on:click=move |_| {
                  let path = selected_path.get().or_else(|| browse.get_untracked().map(|listing| listing.path)).unwrap_or_default();
                  spawn_workspace_adopt(state, path);
                  browse.set(None);
                  child.set(None);
                  selected_path.set(None);
                }>{move || copy_value(&locale.get(), "directory-browser:browser.open")}</button>
              </div>
            </div>
            <Show when=move || create_open.get()><div class="dp-createMask"><div class="dp-createDialog" role="dialog" aria-modal="true">
              <div class="dp-createBody"><h3 class="dp-createTitle">{move || copy_value(&locale.get(), "directory-browser:browser.newFolder")}</h3><p class="dp-createIn">{create_in_label.clone()}</p>
              <input class="dp-createInput" type="text" placeholder=move || copy_value(&locale.get(), "directory-browser:browser.untitledFolder") aria-label=move || copy_value(&locale.get(), "directory-browser:browser.folderName") prop:value=move || create_name.get() on:input=move |event| create_name.set(event_target_value(&event))/>
              {move || create_error.get().map(|error| view! { <div class="dp-error" role="alert">{error}</div> })}</div>
              <div class="dp-createActions"><button type="button" class="dsh-button" on:click=move |_| create_open.set(false)>{move || copy_value(&locale.get(), "directory-browser:browser.cancel")}</button><button type="button" class="dsh-button dsh-buttonPrimary" disabled=move || create_name.with(|name| name.trim().is_empty()) on:click=move |_| {
                let name = create_name.get().trim().to_owned();
                let path = selected_path.get().or_else(|| browse.get_untracked().map(|listing| listing.path)).unwrap_or_default();
                let refresh_path = path.clone();
                wasm_bindgen_futures::spawn_local(async move {
                  match unary_call("directoryPicker/createDirectory", json!({"path":path,"name":name})).await {
                    Ok(_) => {
                      create_open.set(false);
                      load_directory_signal(browse, browse_error, Some(refresh_path.clone())).await;
                    }
                    Err(error) => create_error.set(Some(error)),
                  }
                });
              }>{move || copy_value(&locale.get(), "directory-browser:browser.create")}</button></div>
            </div></div></Show>
          </div>
        }
      })}
    }
}

#[component]
fn Sidebar(collapsed: RwSignal<bool>, state: ShellState) -> impl IntoView {
    let locale = state.locale;
    view! {
      <div class=move || if collapsed.get() { "sb-root sb-collapsed" } else { "sb-root sb-wide" }>
        <div class="sb-logoRow" data-window-drag>
          <button type="button" class="sb-brand" aria-label=move || copy_value(&locale.get(), "sidebar:session.new.label")>
            <span class="sb-brandIdentity"><span class="sb-brandMark"><span class="sb-copyVersion" data-copy-version>{fish(24, "")}</span></span><span class="sb-brandName"><span class="sb-localBuildBrand sb-copyVersion" data-copy-version><span class="sb-localBuildTitle">"DSH Local Build"</span><span class="sb-buildVersion">"0.2.3-alpha.2-4b399c3"</span></span></span></span>
          </button>
          <button type="button" class="sb-iconButton toggle" aria-label=move || copy_value(&locale.get(), if collapsed.get() { "sidebar:toggle.open" } else { "sidebar:toggle.collapse" }) on:click=move |_| collapsed.update(|value| *value = !*value)>
            <span class="sb-panelIcon">{panel_icon(16)}</span><span class="sb-railMark">{fish(20, "")}</span>
          </button>
        </div>
        <div class="sb-newSessionRow"><button type="button" class="sb-newSession" aria-label=move || copy_value(&locale.get(), "sidebar:session.new.label") on:click=move |_| {
            let workspace = state.selected_workspace.get_untracked().or_else(|| state.workspaces.get_untracked().first().map(|row| row.id.clone()));
            wasm_bindgen_futures::spawn_local(create_session(state, workspace));
        }><span class="sb-newSessionLabelMask"><span class="sb-newSessionContent">{new_chat_icon(14)}<span class="sb-newSessionLabel sb-wide">{move || copy_value(&locale.get(), "sidebar:session.new")}</span></span></span></button></div>
        <div class="sb-scrollRegion"><div class="sb-scrollArea" data-sidebar-scrollport>
          <nav class="sb-panelList" aria-label=move || copy_value(&locale.get(), "sidebar:panels.label")>
            <div class="sb-panelEntry sb-panelEntryWide"><button type="button" class="sb-panelRow" aria-label=move || copy_value(&locale.get(), "sidebar:panels.plugins")><span class="sb-panelGlyph">{plugin_icon(16)}</span><span class="sb-panelTitle sb-wide">{move || copy_value(&locale.get(), "sidebar:panels.plugins")}</span><span class="sb-panelTrailing"></span></button></div>
            <div class="sb-panelEntry sb-panelEntryWide"><button type="button" class="sb-panelRow" aria-label=move || copy_value(&locale.get(), "sidebar:panels.automationTasks")><span class="sb-panelGlyph">{clock_icon(16)}</span><span class="sb-panelTitle sb-wide">{move || copy_value(&locale.get(), "sidebar:panels.automationTasks")}</span><span class="sb-panelTrailing"></span></button></div>
            <div class="sb-panelEntry sb-panelEntryWide"><button type="button" class="sb-panelRow" aria-label=move || copy_value(&locale.get(), "sidebar:panels.more") aria-haspopup="menu"><span class="sb-panelGlyph">{apps_add_icon(16)}</span><span class="sb-panelTitle sb-wide">{move || copy_value(&locale.get(), "sidebar:panels.more")}</span><span class="sb-panelTrailing"></span></button></div>
          </nav>
          <div class="sb-regionArea" aria-label=move || copy_value(&locale.get(), "sidebar:navigation.label")><div class="wbb-root">
            <div class="wbb-sectionHeader"><span class="wbb-sectionLabel">{move || copy_value(&locale.get(), "sidebar:workspaces")}</span><div class="wbb-searchSlot"><button type="button" class="wbb-iconButton" aria-label=move || copy_value(&locale.get(), "sidebar:session.search")>{search_icon(16)}</button></div><div class="wbb-headerActions"><button type="button" class="wbb-iconButton" aria-label=move || copy_value(&locale.get(), "sidebar:workspace.viewOptions")>{sliders_icon(16)}</button><button type="button" class="wbb-iconButton" aria-label=move || copy_value(&locale.get(), "workspace:menu.addWorkspace") on:click=move |_| open_menu(state, "workspace")>{project_add_icon(16)}</button></div></div>
            <div class="wbb-listArea"><div class="wbb-list">
              {move || state.workspaces.get().into_iter().map(|row| view! { <WorkspaceSection row=row state=state/> }).collect_view()}
            </div></div>
          </div></div>
        </div><span class="sb-scrollFade" aria-hidden="true"></span></div>
        <div class="sb-footArea"><div class="sb-footerActions"><button type="button" class="sb-panelRow" aria-label=move || copy_value(&locale.get(), "sidebar:panels.more")><span class="sb-panelGlyph">{more_icon(16)}</span><span class="sb-panelTitle sb-wide">{move || copy_value(&locale.get(), "sidebar:panels.more")}</span></button></div><div class="sb-settingsArea"></div></div>
      </div>
    }
}

fn open_menu(state: ShellState, menu: &'static str) {
    let opening = state.active_menu.get_untracked() != Some(menu);
    state.active_menu.set(opening.then_some(menu));
    if !opening {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(0).await;
        let selector = format!("[data-menu='{menu}'] [role='menuitem']:not([disabled])");
        if let Some(element) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.query_selector(&selector).ok().flatten())
            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = element.focus();
        }
    });
}

fn menu_keydown(event: web_sys::KeyboardEvent) {
    let key = event.key();
    if !matches!(key.as_str(), "ArrowDown" | "ArrowUp" | "Home" | "End") {
        return;
    }
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Some(menu) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .and_then(|element| element.closest(".dsh-workspace-menu").ok().flatten())
    else {
        return;
    };
    let Ok(items) = menu.query_selector_all("[role='menuitem']:not([disabled])") else {
        return;
    };
    if items.length() == 0 {
        return;
    }
    event.prevent_default();
    let active = document.active_element();
    let mut current = None;
    for index in 0..items.length() {
        if items.item(index).as_ref().is_some_and(|node| {
            node.is_same_node(
                active
                    .as_ref()
                    .map(|element| element.unchecked_ref::<web_sys::Node>()),
            )
        }) {
            current = Some(index);
            break;
        }
    }
    let last = items.length() - 1;
    let next = match key.as_str() {
        "Home" => 0,
        "End" => last,
        "ArrowDown" => current.map(|index| (index + 1).min(last)).unwrap_or(0),
        _ => current.map(|index| index.saturating_sub(1)).unwrap_or(last),
    };
    if let Some(element) = items
        .item(next)
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

fn install_menu_lifecycle(state: ShellState) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let click_state = state;
    let click = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        let inside = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|element| {
                element
                    .closest("[data-menu-root],[data-modal-root]")
                    .ok()
                    .flatten()
            })
            .is_some();
        if !inside {
            click_state.active_menu.set(None);
        }
    });
    let _ = document.add_event_listener_with_callback("click", click.as_ref().unchecked_ref());
    click.forget();
    let key_state = state;
    let keydown =
        Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |event: web_sys::KeyboardEvent| {
            if event.key() == "Escape" {
                key_state.active_menu.set(None);
            }
        });
    let _ = document.add_event_listener_with_callback("keydown", keydown.as_ref().unchecked_ref());
    keydown.forget();
}

fn spawn_permission_select(state: ShellState, preset: String) {
    state.current_permission.set(preset.clone());
    if let Some(session_id) = state.session_id.get_untracked() {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = unary_call(
                "permissionPresets/set",
                json!({"request":{"sessionId":session_id,"preset":preset}}),
            )
            .await;
        });
    }
}

#[component]
fn Composer(state: ShellState) -> impl IntoView {
    let locale = state.locale;
    let empty = move || state.draft.with(|text| text.trim().is_empty());
    let permission_confirmation = RwSignal::new(None::<String>);
    let permission_acknowledged = RwSignal::new(false);
    let model_query = RwSignal::new(String::new());
    view! {
      <div class="ib-root ib-hero">
        <div class="ib-dock"></div>
        <div class="ib-card" data-composer-card>
          <div class="ib-scroll"><div class="ib-grow">
            <div class="ib-input" contenteditable=move || (!state.sending.get()).to_string() role="textbox" aria-multiline="true" aria-label=move || copy_value(&locale.get(), "conversation:placeholder.hero") data-composer-input data-placeholder=move || copy_value(&locale.get(), "conversation:placeholder.hero") on:input=move |event| {
              if let Some(target) = event.target() {
                let element: web_sys::HtmlElement = target.unchecked_into();
                state.draft.set(element.text_content().unwrap_or_default());
              }
            } on:keydown=move |event| {
              if event.key() == "Enter" && !event.shift_key() {
                event.prevent_default();
                wasm_bindgen_futures::spawn_local(send_prompt(state));
              }
            }></div>
            <Show when=empty><div class="ib-placeholder">{move || copy_value(&locale.get(), "conversation:placeholder.hero")}</div></Show>
          </div></div>
          <div class="ib-row">
            <div class="ib-tools"><button type="button" class="ib-add" aria-label=move || copy_value(&locale.get(), "conversation:input.commands") aria-haspopup="listbox">{plus_icon(14)}</button><div class="ib-modes"><span class="dsh-menuAnchor" data-menu-root><button type="button" class="ps-trigger" aria-haspopup="menu" aria-expanded=move || (state.active_menu.get() == Some("permission")).to_string() aria-label=move || format!("Access mode, current: {}", permission_label(&state.current_permission.get(), &locale.get())) on:click=move |_| open_menu(state, "permission")><span class="ps-triggerIcon">{workspace_write_icon(16)}</span><span class="ps-triggerLabel">{move || permission_label(&state.current_permission.get(), &locale.get())}</span><span class=move || if state.active_menu.get() == Some("permission") { "ps-chevron ps-chevronOpen" } else { "ps-chevron" }>{chevron_icon(14)}</span></button>
              <Show when=move || state.active_menu.get() == Some("permission")><div class="dsh-workspace-menu dsh-menuComposerPermission" data-menu="permission" role="menu" on:keydown=menu_keydown>
                {move || state.permissions.get().into_iter().map(|row| {
                  let value = row.value.clone();
                  let select_value = row.value.clone();
                  view! { <button type="button" role="menuitem" data-selected=move || (state.current_permission.get() == value).then_some("true") on:click=move |_| {
                    state.active_menu.set(None);
                    if select_value == "danger-full-access" || select_value == "auto-review" {
                      permission_acknowledged.set(false);
                      permission_confirmation.set(Some(select_value.clone()));
                    } else {
                      spawn_permission_select(state, select_value.clone());
                    }
                  }><span><strong>{row.label}</strong><br/><small>{row.description.unwrap_or_default()}</small></span></button> }
                }).collect_view()}
              </div></Show>
            </span></div></div>
            <div class="ib-trailing"><div class="ib-standardControls"><div class="ms-root" data-menu-root><button type="button" class="ms-trigger" aria-haspopup="menu" aria-expanded=move || (state.active_menu.get() == Some("model")).to_string() aria-label=move || copy_value(&locale.get(), "model:trigger.selectAria") on:click=move |_| open_menu(state, "model")><span class="ms-triggerIcon">{data_icon(16)}</span><span class="ms-triggerLabel">{move || state.selected_model.get().map(|(_, label)| label).unwrap_or_else(|| copy_value(&locale.get(), "model:trigger.fallback"))}</span><span class=move || if state.active_menu.get() == Some("model") { "ms-chevron ms-chevronOpen" } else { "ms-chevron" }>{chevron_icon(14)}</span></button>
              <Show when=move || state.active_menu.get() == Some("model")><div class="dsh-workspace-menu dsh-menuComposerModel" data-menu="model" role="menu" on:keydown=menu_keydown>
                <input class="hs-modalInput hs-modalInputMenu" placeholder=move || copy_value(&locale.get(), "model:search.placeholder") on:input=move |event| {
                  if let Some(target) = event.target() { model_query.set(target.unchecked_into::<web_sys::HtmlInputElement>().value()); }
                }/>
                {move || {
                  let query = model_query.get().to_ascii_lowercase();
                  state.models.get().into_iter().filter(|row| query.is_empty() || row.label.to_ascii_lowercase().contains(&query) || row.group.to_ascii_lowercase().contains(&query)).map(|row| {
                    let provider = row.provider.clone(); let model = row.model.clone(); let label = row.label.clone();
                    let selected = state.selected_model.get().map(|(_, selected)| selected == label).unwrap_or(false);
                    view! { <button type="button" role="menuitem" data-selected=selected.then_some("true") on:click=move |_| {
                      state.active_menu.set(None);
                      state.selected_model.set(Some((model.clone(), label.clone())));
                      if let Some(session_id) = state.session_id.get_untracked() {
                        let provider = provider.clone(); let model = model.clone();
                        wasm_bindgen_futures::spawn_local(async move {
                          let _ = unary_call("session/selectModel", json!({"request":{"sessionId":session_id,"provider":provider,"model":model}})).await;
                        });
                      }
                    }><span><strong>{row.label}</strong><br/><small>{format!("{}{}", row.group, row.effort.map(|effort| format!(" · {effort}")).unwrap_or_default())}</small></span></button> }
                  }).collect_view()
                }}
                <Show when=move || state.models.get().is_empty()><div class="ms-empty">{move || copy_value(&locale.get(), "model:empty.models")}</div></Show>
              </div></Show>
            </div></div><div class="ib-activity"><div class="dsh-displayContents"></div></div><button type="button" class="ib-primary" aria-label=move || copy_value(&locale.get(), if state.sending.get() { "conversation:input.sending" } else { "conversation:input.send" }) disabled=move || empty() || state.sending.get() on:click=move |_| wasm_bindgen_futures::spawn_local(send_prompt(state))>{send_icon(16)}</button></div>
          </div>
        </div>
        <Show when=move || permission_confirmation.get().is_some()><div class="dsh-riskBackdrop"><div class="dsh-riskModal" role="dialog" aria-modal="true">
          <h2>{move || if permission_confirmation.get().as_deref() == Some("auto-review") { copy_value(&locale.get(), "permission.access:auto.confirm.title") } else { copy_value(&locale.get(), "permission.access:confirm.title") }}</h2>
          <p>{move || if permission_confirmation.get().as_deref() == Some("auto-review") { copy_value(&locale.get(), "permission.access:auto.confirm.description") } else { copy_value(&locale.get(), "permission.access:confirm.description") }}</p>
          <label class="dsh-riskAcknowledge"><input type="checkbox" on:change=move |event| {
            if let Some(target) = event.target() { permission_acknowledged.set(target.unchecked_into::<web_sys::HtmlInputElement>().checked()); }
          }/><span>{move || if permission_confirmation.get().as_deref() == Some("auto-review") { copy_value(&locale.get(), "permission.access:auto.confirm.acknowledge") } else { copy_value(&locale.get(), "permission.access:confirm.acknowledge") }}</span></label>
          <div class="dsh-riskActions"><button type="button" class="dsh-riskCancel" on:click=move |_| {
            permission_acknowledged.set(false);
            permission_confirmation.set(None);
          }>{move || copy_value(&locale.get(), "permission.access:confirm.cancel")}</button><button type="button" class="dsh-riskConfirm" disabled=move || !permission_acknowledged.get() on:click=move |_| {
            if let Some(preset) = permission_confirmation.get() {
              spawn_permission_select(state, preset);
            }
            permission_acknowledged.set(false);
            permission_confirmation.set(None);
          }>{move || if permission_confirmation.get().as_deref() == Some("auto-review") { copy_value(&locale.get(), "permission.access:auto.confirm.enable") } else { copy_value(&locale.get(), "permission.access:confirm.enable") }}</button></div>
        </div></div></Show>
      </div>
    }
}

#[component]
fn Hero(state: ShellState) -> impl IntoView {
    let browse = RwSignal::new(None::<DirectoryListing>);
    let browse_error = RwSignal::new(None::<String>);
    let locale = state.locale;
    view! {
      <div class="cr-composerStack cr-composerHero">
        <div class="hs-root"><div class="hs-stack">
          <div class="hs-headline"><span class="hs-fishHitbox">{fish(34, "hs-fish")}</span><span class="hs-titleGroup"><span>{move || copy_value(&locale.get(), "conversation:hero.headline")}</span><span class="hs-previewBadge">{move || copy_value(&locale.get(), "conversation:hero.preview")}</span></span></div>
          <div class="hs-body"></div>
        </div></div>
        <div class="cr-heroWorkspaceRow">
          <span class="dsh-menuAnchor" data-menu-root>
          <button type="button" class="hs-workspace" aria-label=move || copy_value(&locale.get(), "conversation:hero.chooseWorkspace") aria-haspopup="menu" aria-expanded=move || (state.active_menu.get() == Some("workspace")).to_string() on:click=move |_| open_menu(state, "workspace")>
            <span class="hs-folder">{folder_icon(16)}</span><span class="hs-workspaceLabel">{move || {
              let selected = state.selected_workspace.get();
              let rows = state.workspaces.get();
              rows.iter().find(|row| Some(&row.id) == selected.as_ref()).or_else(|| rows.first()).map(|row| workspace_label_copy(row, &locale.get())).unwrap_or_else(|| copy_value(&locale.get(), "conversation:hero.chooseWorkspace"))
            }}</span><span class="hs-chevron">{chevron_icon(12)}</span>
          </button>
          <Show when=move || state.active_menu.get() == Some("workspace")><div class="dsh-workspace-menu dsh-menuWorkspace" data-menu="workspace" role="menu" on:keydown=menu_keydown>
            {move || state.workspaces.get().into_iter().map(|row| {
              let id = row.id.clone();
              view! { <button type="button" role="menuitem" data-selected=move || (state.selected_workspace.get().as_deref() == Some(id.as_str())).then_some("true") on:click=move |_| {
                state.selected_workspace.set(Some(row.id.clone()));
                state.active_menu.set(None);
                wasm_bindgen_futures::spawn_local(create_session(state, Some(row.id.clone())));
              }>{workspace_label_copy(&row, &locale.get())}</button> }
            }).collect_view()}
            <button type="button" role="menuitem" on:click=move |_| {
              state.active_menu.set(None);
              wasm_bindgen_futures::spawn_local(load_directory_signal(browse, browse_error, None));
            }>{move || copy_value(&locale.get(), "workspace:menu.addWorkspace")}</button>
          </div></Show>
          </span>
          <span class="ap-menuAnchor" data-menu-root><button type="button" class="ap-seat" aria-haspopup="menu" aria-expanded=move || (state.active_menu.get() == Some("preset")).to_string() title=move || state.selected_preset.get() on:click=move |_| open_menu(state, "preset")><span class="ap-seatIcon">{agent_preset_icon(16)}</span><span class="ap-seatLabel">{move || {
            let id = state.selected_preset.get();
            state.presets.get().into_iter().find(|preset| preset.id == id).map(|preset| preset_name_copy(&preset.id, &preset.label, &locale.get())).unwrap_or_else(|| copy_value(&locale.get(), "settings.agentPreset:presetStandardName"))
          }}</span><span class="ap-chevron">{chevron_icon(14)}</span></button>
          <Show when=move || state.active_menu.get() == Some("preset")><div class="dsh-workspace-menu dsh-menuPreset" data-menu="preset" role="menu" on:keydown=menu_keydown>
            {move || state.presets.get().into_iter().map(|preset| {
              let id = preset.id.clone();
              let unavailable = preset.broken.is_some();
              let broken = preset.broken.clone();
              view!{<button type="button" role="menuitem" disabled=unavailable data-selected=move || (state.selected_preset.get() == id).then_some("true") on:click=move |_| {
                state.selected_preset.set(preset.id.clone());
                state.active_menu.set(None);
                if let Some(session_id) = state.session_id.get_untracked() {
                  let selected = preset.id.clone();
                  wasm_bindgen_futures::spawn_local(async move {
                    let _ = unary_call("agentPresets/select", json!({"agentId":session_id,"agentPreset":selected})).await;
                  });
                }
              }><span class="ap-item"><span class="ap-itemName">{preset_name_copy(&preset.id, &preset.label, &locale.get())}{preset.is_default.then_some(" · default").unwrap_or("")}</span><span class="ap-itemDesc">{broken.unwrap_or_else(|| preset_description_copy(&preset.id, preset.description.clone(), &locale.get()))}</span></span></button>}
            }).collect_view()}
          </div></Show>
          </span>
        </div>
        <Composer state=state/>
        <DirectoryBrowserDialog state=state browse=browse browse_error=browse_error/>
      </div>
    }
}

#[component]
fn BrowserApp() -> impl IntoView {
    let initial_width = web_sys::window()
        .and_then(|window| window.inner_width().ok())
        .and_then(|width| width.as_f64())
        .unwrap_or(1440.0);
    let viewport_width = RwSignal::new(initial_width);
    let collapsed = RwSignal::new(initial_width < 1024.0);
    if let Some(window) = web_sys::window() {
        let resize_window = window.clone();
        let listener = Closure::<dyn FnMut()>::new(move || {
            let width = resize_window
                .inner_width()
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or_else(|| viewport_width.get_untracked());
            let previous = viewport_width.get_untracked();
            if (previous < 1024.0) != (width < 1024.0) || (previous < 768.0) != (width < 768.0) {
                collapsed.set(width < 1024.0);
            }
            viewport_width.set(width);
        });
        let _ =
            window.add_event_listener_with_callback("resize", listener.as_ref().unchecked_ref());
        listener.forget();
    }
    let locale = RwSignal::new(detect_locale());
    if let Some(document) = web_sys::window().and_then(|window| window.document()) {
        if let Some(element) = document.document_element() {
            let _ = element.set_attribute("lang", &locale.get_untracked());
        }
    }
    let state = ShellState {
        draft: RwSignal::new(String::new()),
        workspaces: RwSignal::new(Vec::new()),
        selected_workspace: RwSignal::new(None),
        active_menu: RwSignal::new(None),
        session_id: RwSignal::new(None),
        sessions: RwSignal::new(Vec::new()),
        transcript: RwSignal::new(Vec::new()),
        connection_error: RwSignal::new(None),
        notice: RwSignal::new(None),
        models: RwSignal::new(Vec::new()),
        selected_model: RwSignal::new(None),
        permissions: RwSignal::new(Vec::new()),
        current_permission: RwSignal::new("workspace-write".to_owned()),
        presets: RwSignal::new(Vec::new()),
        selected_preset: RwSignal::new("standard".to_owned()),
        sending: RwSignal::new(false),
        running_since: RwSignal::new(None),
        running_now: RwSignal::new(browser_now_ms()),
        follow_generation: RwSignal::new(0),
        locale,
    };
    install_menu_lifecycle(state);
    let clock_state = state;
    let clock = gloo_timers::callback::Interval::new(1_000, move || {
        if clock_state.running_since.get_untracked().is_some() {
            clock_state.running_now.set(browser_now_ms());
        }
    });
    clock.forget();
    wasm_bindgen_futures::spawn_local(async move {
        if let Some(window) = web_sys::window() {
            if let Ok(search) = window.location().search() {
                if let Some(token) = search
                    .strip_prefix("?token=")
                    .and_then(|query| query.split('&').next())
                {
                    let _ = Request::get(&format!("/connect?token={token}"))
                        .redirect(web_sys::RequestRedirect::Manual)
                        .send()
                        .await;
                }
            }
        }
        match unary_call("workspace/initializeDefault", json!({})).await {
            Ok(value) => {
                if let Some(row) = parse_workspace(&value) {
                    state.selected_workspace.set(Some(row.id.clone()));
                    state.workspaces.update(|rows| {
                        if !rows.iter().any(|existing| existing.id == row.id)
                            && rows.len() < MAX_WORKSPACES
                        {
                            rows.push(row.clone());
                        }
                    });
                    create_session(state, Some(row.id)).await;
                }
                state.connection_error.set(None);
            }
            Err(error) => state.connection_error.set(Some(error)),
        }
        if let Ok(value) = unary_call("settings/describe", json!({})).await {
            if let Some(preference) = value
                .get("namespaces")
                .and_then(Value::as_array)
                .and_then(|namespaces| {
                    namespaces.iter().find(|namespace| {
                        namespace.get("ns").and_then(Value::as_str) == Some("locale")
                    })
                })
                .and_then(|namespace| namespace.get("value"))
                .and_then(|value| value.get("preference"))
                .and_then(Value::as_str)
                .and_then(supported_locale)
            {
                state.locale.set(preference.clone());
                if let Some(element) = web_sys::window()
                    .and_then(|window| window.document())
                    .and_then(|document| document.document_element())
                {
                    let _ = element.set_attribute("lang", &preference);
                }
            }
        }
        if let Ok(value) = unary_call("session/modelCatalog", json!({})).await {
            let rows = parse_model_catalog(&value);
            if let Some(default) = value.get("default") {
                let provider = default
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let model = default
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if let Some(row) = rows
                    .iter()
                    .find(|row| row.provider == provider && row.model == model)
                {
                    state
                        .selected_model
                        .set(Some((row.model.clone(), row.label.clone())));
                }
            }
            state.models.set(rows);
        }
        if let Ok(value) = unary_call("permissionPresets/catalog", json!({})).await {
            let rows = parse_permissions(&value, &state.locale.get_untracked());
            if let Some(default) = value.get("defaultPreset").and_then(Value::as_str) {
                state.current_permission.set(default.to_owned());
            }
            state.permissions.set(rows);
        }
        if let Ok(value) = unary_call("agentPresets/list", json!({})).await {
            let rows = parse_presets(&value);
            if let Some(default) = rows.iter().find(|preset| preset.is_default) {
                state.selected_preset.set(default.id.clone());
            }
            state.presets.set(rows);
        }
    });
    view! {
      <div class="dsh-wasm-root">
        <div class="af-frame" data-sidebar-drawer=move || (viewport_width.get() < 768.0).then_some("") data-sidebar-collapsed=move || collapsed.get().then_some("")>
          <div class="af-sidebarCol"><Sidebar collapsed=collapsed state=state/></div>
          <div class="af-drawerMask" on:click=move |_| collapsed.set(true)></div>
          <Show when=move || collapsed.get()><div class="af-leadingSeat"><button type="button" class="sb-iconButton" aria-label=move || copy_value(&state.locale.get(), "sidebar:toggle.open") on:click=move |_| collapsed.set(false)>{panel_icon(16)}</button></div></Show>
          <div class="af-centerCol"><div class="af-mainPanel">
            <div class="cr-root" data-phase=move || if state.sending.get() || !state.transcript.get().is_empty() { "active" } else { "hero" }>
              <div class="cr-header cr-headerBlank"><div class="cr-titleRow"><div class="cr-titleCluster"></div><div class="cr-headerUtilities"></div><div class="cr-headerCorner"></div></div></div>
              <div class="cr-body"><div class="cr-scrollBody">
                {move || (!state.transcript.get().is_empty() || state.running_since.get().is_some()).then(|| view! {
                  <div class="cr-viewArea"><div class="tm-column">
                    {state.transcript.get().into_iter().map(|message| {
                      let role = message.role.clone();
                      view! {
                        <div class=move || if role == "user" { "tm-userRow" } else { "tm-assistantRow" }>
                          {if role == "user" {
                            view! { <div class="tm-userStack"><div class="tm-bubble" data-message-bubble="">{message.text.clone()}</div></div> }.into_any()
                          } else {
                            view! { <div class="tm-assistantText">{message.text.clone()}</div>
                              {message.usage.map(|(input, output, total)| view! {
                                <div class="tm-turnStats">{format!("{} in · {} out · {} total · Completed in {}s", input, output, total, message.duration_ms.unwrap_or(1000).max(1000) / 1000)}</div>
                              })}
                          }.into_any()
                          }}
                        </div>
                      }
                    }).collect_view()}
                    {move || state.running_since.get().map(|start| {
                      let elapsed = state.running_now.get().saturating_sub(start).max(1000);
                      let total = elapsed / 1000;
                      let hours = total / 3600;
                      let minutes = (total / 60) % 60;
                      let seconds = total % 60;
                      let mut duration = String::new();
                      if hours > 0 { duration.push_str(&format!("{}{}", hours, copy_value(&locale.get(), "chat:duration.hourUnit"))); }
                      if total >= 60 { duration.push_str(&format!("{}{}", minutes, copy_value(&locale.get(), "chat:duration.minuteUnit"))); }
                      duration.push_str(&format!("{}{}", seconds, copy_value(&locale.get(), "chat:duration.secondUnit")));
                      let label = copy_value(&locale.get(), "chat:deepDivingFor").replace("{duration}", &duration);
                      view! { <div class="tm-running" data-chat-running role="status"><span class="tm-runningDivider" aria-hidden="true"></span><span class="tm-runningContent">{running_whale_icon()}<span class="tm-runningText">{label}</span></span></div> }
                    })}
                  </div></div>
                })}
                <div class="cr-composerSeat">{move || if state.sending.get() || !state.transcript.get().is_empty() { view! { <Composer state=state/> }.into_any() } else { view! { <Hero state=state/> }.into_any() }}</div>
              </div></div>
            </div>
          </div></div>
          <div class="af-rightbarCol"></div>
          <div class="af-bottomRow"></div><div class="af-overlayLayer"></div>
        </div>
        {move || state.connection_error.get().map(|error| view! { <div class="dsh-connection-banner" role="status">{format!("Host connection is unavailable: {error}")}</div> })}
        {move || state.notice.get().map(|notice| view! { <div class="dsh-connection-banner dsh-connection-bannerNotice" role="status">{notice}</div> })}
      </div>
    }
}

#[wasm_bindgen(start)]
pub fn start_browser_app() {
    console_error_panic_hook::set_once();
    let root = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id("root"))
        .expect("web app: missing #root");
    leptos::mount::mount_to(root.unchecked_into(), BrowserApp).forget();
}
