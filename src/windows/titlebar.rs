//! Keep the tabs interactive and mark only the surrounding space as caption.
//! GPUI maps these hit targets to native Windows drag, snap and caption actions.
use super::{BAD, DIM, HAIR, Monitor, SURFACE, TEXT, Tab, c, mono, tabs};
use gpui::{
    Entity, FontWeight, Image, ImageFormat, IntoElement, WindowControlArea as Area, div, img,
    prelude::*, px,
};
use std::sync::{Arc, LazyLock};

static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../windows/titlebar.png").to_vec(),
    ))
});

fn button(area: Area, glyph: &'static str) -> impl IntoElement {
    div()
        .window_control_area(area)
        .flex_none()
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(10.))
        .text_color(c(TEXT))
        .hover(move |s| {
            if area == Area::Close {
                s.bg(c(BAD)).text_color(c(0xffffff))
            } else {
                s.bg(c(0x303136))
            }
        })
        .child(glyph)
}

pub(super) fn titlebar(
    summary: String,
    tab: Tab,
    settings_open: bool,
    monitor: &Entity<Monitor>,
    maximized: bool,
    wide: bool,
) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(40.))
        .bg(c(SURFACE))
        .border_b_1()
        .border_color(c(HAIR))
        .child(
            div()
                .window_control_area(Area::Drag)
                .h_full()
                .flex()
                .items_center()
                .px_3()
                .gap_2()
                .font_weight(FontWeight::SEMIBOLD)
                .child(img(ICON.clone()).size(px(20.)))
                .child("Headroom"),
        )
        .child(tabs(tab, settings_open, monitor))
        .child(
            div()
                .window_control_area(Area::Drag)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .overflow_hidden()
                .when(wide, |d| {
                    d.child(mono(summary).ml_4().text_color(c(DIM)).text_size(px(12.)))
                }),
        )
        .child(button(Area::Min, "\u{e921}"))
        .child(button(
            Area::Max,
            if maximized { "\u{e923}" } else { "\u{e922}" },
        ))
        .child(button(Area::Close, "\u{e8bb}"))
}
