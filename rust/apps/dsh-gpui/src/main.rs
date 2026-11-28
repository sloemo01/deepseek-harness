use gpui::{
    App, Application, Bounds, Context, SharedString, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};

struct HarnessShell {
    status: SharedString,
}

impl HarnessShell {
    fn sidebar_row(label: &'static str, active: bool) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .h(px(32.0))
            .px_3()
            .rounded_md()
            .when(active, |row| row.bg(rgb(0x273244)))
            .when(!active, |row| row.hover(|hover| hover.bg(rgb(0x1f2937))))
            .text_color(if active { rgb(0xffffff) } else { rgb(0x9ca3af) })
            .child(label)
    }

    fn message(author: &'static str, body: &'static str, user: bool) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded_lg()
            .bg(if user { rgb(0x243447) } else { rgb(0x1f2937) })
            .border_1()
            .border_color(rgb(0x344155))
            .child(div().text_xs().text_color(rgb(0x8ea2c0)).child(author))
            .child(div().text_color(rgb(0xe5e7eb)).child(body))
    }
}

impl Render for HarnessShell {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(0x0f172a))
            .text_color(rgb(0xe5e7eb))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(260.0))
                    .h_full()
                    .bg(rgb(0x111827))
                    .border_r_1()
                    .border_color(rgb(0x263244))
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("DeepSeek Harness"),
                    )
                    .child(Self::sidebar_row("New session", true))
                    .child(Self::sidebar_row("Workspace", false))
                    .child(Self::sidebar_row("Files", false))
                    .child(Self::sidebar_row("Terminal", false))
                    .child(Self::sidebar_row("Browser", false))
                    .child(div().flex_1())
                    .child(Self::sidebar_row("Settings", false)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .child(
                        div()
                            .h(px(48.0))
                            .w_full()
                            .border_b_1()
                            .border_color(rgb(0x263244))
                            .flex()
                            .items_center()
                            .px_4()
                            .justify_between()
                            .child(div().child("Session"))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0x8ea2c0))
                                    .child(self.status.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .p_4()
                            .gap_3()
                            .child(Self::message(
                                "You",
                                "Rewrite DeepSeek Harness in Rust and GPUI.",
                                true,
                            ))
                            .child(Self::message(
                                "Harness",
                                "Rust backend and GPUI migration scaffold is bootstrapped.",
                                false,
                            )),
                    )
                    .child(
                        div()
                            .h(px(88.0))
                            .border_t_1()
                            .border_color(rgb(0x263244))
                            .p_4()
                            .child(
                                div()
                                    .size_full()
                                    .rounded_lg()
                                    .bg(rgb(0x111827))
                                    .border_1()
                                    .border_color(rgb(0x344155))
                                    .p_3()
                                    .text_color(rgb(0x6b7280))
                                    .child("Message Harness…"),
                            ),
                    ),
            )
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| HarnessShell {
                    status: "Rust scaffold".into(),
                })
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
