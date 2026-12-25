//! Shared Notion-inspired appearance, widgets, fonts, and lightweight Markdown rendering.
use eframe::egui::{
    self, Align2, Color32, Context, FontData, FontFamily, FontId, Rect, RichText, Stroke, Vec2,
};
use std::{path::PathBuf, sync::Arc};
// Calm warm neutrals, restrained blue action color and soft database tags.
pub(crate) const BLUE: Color32 = Color32::from_rgb(45, 114, 185);
pub(crate) const TEXT: Color32 = Color32::from_rgb(55, 53, 47);
pub(crate) const MUTED: Color32 = Color32::from_rgb(120, 119, 113);
pub(crate) const LINE: Color32 = Color32::from_rgb(233, 232, 229);
pub(crate) const BG: Color32 = Color32::from_rgb(247, 247, 245);
pub(crate) const SELECTED: Color32 = Color32::from_rgb(234, 233, 230);
pub(crate) const HOVER: Color32 = Color32::from_rgb(244, 244, 242);
pub(crate) const SELECT_ROW: Color32 = Color32::from_rgb(240, 245, 250);
pub(crate) const RED: Color32 = Color32::from_rgb(174, 83, 70);
pub(crate) fn heading(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heading".into()))
}
pub(crate) fn label(ui: &mut egui::Ui, s: &str) {
    ui.label(RichText::new(s).size(12.).color(MUTED));
}
pub(crate) fn action_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(Color32::WHITE).size(13.))
        .fill(BLUE)
        .stroke(Stroke::NONE)
        .corner_radius(5)
}
pub(crate) fn quiet_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(MUTED).size(13.)).frame(false)
}
// Centered text and color alone indicate selection; no decorative symbols.
pub(crate) fn chip(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    selected: bool,
    height: f32,
) -> egui::Response {
    let fg = if selected {
        Color32::from_rgb(45, 99, 152)
    } else {
        MUTED
    };
    let bg = if selected {
        Color32::from_rgb(233, 241, 250)
    } else {
        Color32::WHITE
    };
    let border = if selected {
        Color32::from_rgb(197, 217, 239)
    } else {
        LINE
    };
    let button = egui::Button::new(RichText::new(label).color(Color32::TRANSPARENT).size(12.5))
        .fill(bg)
        .stroke(Stroke::new(1_f32, border))
        .corner_radius(6.);
    let response = ui.add_sized([width, height], button);
    let painter = ui.painter();
    painter.text(
        response.rect.center(),
        Align2::CENTER_CENTER,
        label,
        if selected {
            heading(13.)
        } else {
            FontId::proportional(13.)
        },
        fg,
    );
    response
}
pub(crate) fn configure(ctx: &Context) -> bool {
    let mut style = (*ctx.style()).clone();
    let mut v = egui::Visuals::light();
    v.override_text_color = None;
    v.window_fill = Color32::WHITE;
    v.panel_fill = Color32::WHITE;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = BG;
    v.code_bg_color = BG;
    v.selection.bg_fill = SELECT_ROW;
    v.selection.stroke = Stroke::new(1_f32, BLUE);
    v.window_stroke = Stroke::new(1_f32, LINE);
    for (w, fill, border, fg) in [
        (&mut v.widgets.noninteractive, Color32::WHITE, LINE, TEXT),
        (&mut v.widgets.inactive, Color32::WHITE, LINE, TEXT),
        (
            &mut v.widgets.hovered,
            HOVER,
            Color32::from_rgb(218, 217, 214),
            TEXT,
        ),
        (
            &mut v.widgets.active,
            SELECTED,
            Color32::from_rgb(205, 204, 200),
            TEXT,
        ),
        (
            &mut v.widgets.open,
            Color32::WHITE,
            Color32::from_rgb(218, 217, 214),
            TEXT,
        ),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1_f32, border);
        w.fg_stroke = Stroke::new(1_f32, fg);
        w.corner_radius = egui::CornerRadius::same(5);
        w.expansion = 0.;
    }
    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(8., 6.);
    style.spacing.interact_size = Vec2::new(38., 28.);
    style.spacing.button_padding = Vec2::new(8., 4.);
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(13.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(13.));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, heading(22.));
    ctx.set_theme(egui::Theme::Light);
    ctx.set_style_of(egui::Theme::Light, style.clone());
    ctx.set_style_of(egui::Theme::Dark, style);
    let windows = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:/Windows"));
    let candidates = [
        (windows.join("Fonts/msyh.ttc"), 0),
        (windows.join("Fonts/simsun.ttc"), 0),
        (
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            2,
        ),
    ];
    let mut fonts = egui::FontDefinitions::default();
    let mut cjk_found = false;
    for (p, index) in candidates {
        if let Ok(bytes) = std::fs::read(p) {
            let mut cjk = FontData::from_owned(bytes);
            cjk.index = index;
            fonts.font_data.insert("cjk".into(), Arc::new(cjk));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push("cjk".into());
            }
            cjk_found = true;
            break;
        }
    }
    if let Ok(bytes) = std::fs::read(windows.join("Fonts/segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".into());
    }
    let mut heading_names = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, path, index) in [
        ("heading-cjk", windows.join("Fonts/msyhbd.ttc"), 0),
        (
            "heading-cjk-linux",
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
            2,
        ),
        ("heading-latin", windows.join("Fonts/seguisb.ttf"), 0),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            let mut font = FontData::from_owned(bytes);
            font.index = index;
            fonts.font_data.insert(name.into(), Arc::new(font));
            heading_names.insert(0, name.into());
        }
    }
    fonts
        .families
        .insert(FontFamily::Name("heading".into()), heading_names);
    ctx.set_fonts(fonts);
    cjk_found
}
pub(crate) fn markdown(ui: &mut egui::Ui, s: &str) {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut job = egui::text::LayoutJob::default();
    let mut strong = false;
    let mut italic = false;
    let mut heading = false;
    let mut code = false;
    let append = |job: &mut egui::text::LayoutJob,
                  txt: &str,
                  strong: bool,
                  italic: bool,
                  heading: bool,
                  code: bool| {
        let mut fmt = egui::TextFormat {
            font_id: FontId::new(
                if heading { 17. } else { 14. },
                if code {
                    FontFamily::Monospace
                } else {
                    FontFamily::Proportional
                },
            ),
            color: TEXT,
            italics: italic,
            line_height: Some(if heading { 29. } else { 24. }),
            ..Default::default()
        };
        if strong || heading {
            fmt.font_id.family = FontFamily::Name("heading".into());
            fmt.color = TEXT;
        }
        if code {
            fmt.background = BG;
        }
        job.append(txt, 0., fmt);
    };
    let mut events = Parser::new_ext(s, Options::ENABLE_TASKLISTS).peekable();
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::Strong) => strong = true,
            Event::End(TagEnd::Strong) => strong = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Heading { .. }) => heading = true,
            Event::End(TagEnd::Heading(_)) => {
                heading = false;
                append(&mut job, "\n", false, false, false, false);
            }
            Event::Start(Tag::CodeBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock) => {
                code = false;
                append(&mut job, "\n", false, false, false, false);
            }
            Event::Start(Tag::Item) => {
                if !matches!(events.peek(), Some(Event::TaskListMarker(_))) {
                    append(&mut job, "•  ", false, false, false, false)
                }
            }
            Event::TaskListMarker(checked) => append(
                &mut job,
                if checked { "☑  " } else { "☐  " },
                false,
                false,
                false,
                false,
            ),
            Event::Code(v) => append(&mut job, &v, false, false, false, true),
            Event::Text(v) => append(&mut job, &v, strong, italic, heading, code),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Item) => append(&mut job, "\n", false, false, false, false),
            _ => {}
        }
    }
    ui.label(job);
}

pub(crate) fn chevron(
    ui: &egui::Ui,
    rect: Rect,
    visuals: &egui::style::WidgetVisuals,
    is_open: bool,
    _: egui::AboveOrBelow,
) {
    let c = rect.center();
    let dir = if is_open { -1. } else { 1. };
    let stroke = Stroke::new(1.4_f32, visuals.fg_stroke.color);
    ui.painter().line_segment(
        [c + Vec2::new(-4., -2. * dir), c + Vec2::new(0., 2. * dir)],
        stroke,
    );
    ui.painter().line_segment(
        [c + Vec2::new(0., 2. * dir), c + Vec2::new(4., -2. * dir)],
        stroke,
    );
}
