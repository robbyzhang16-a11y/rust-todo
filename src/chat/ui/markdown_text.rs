//! Render each Markdown paragraph as one native text layout. Widgets per
//! inline span have inconsistent baselines and wrap/space independently.
use crate::theme::{heading, BG, BLUE, LINE, MUTED, TEXT};
use eframe::egui::{
    self, text::LayoutJob, Align, FontId, Layout, Sense, Stroke, TextFormat, Ui, Vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

const BODY_SIZE: f32 = 13.5;
const BODY_LINE: f32 = 22.;
const LIST_INDENT: f32 = 20.;
const QUOTE_INDENT: f32 = 12.;

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
}

pub(super) fn render_text_blocks(ui: &mut Ui, cache: &mut CommonMarkCache, source: &str) {
    // Preserve existing rendering for special Markdown features; paragraphs,
    // headings, lists, quotes, links and inline code use one shared layout.
    let events: Vec<_> = Parser::new_ext(source, options()).collect();
    if events.iter().any(|event| {
        matches!(
            event,
            Event::Start(Tag::Image { .. } | Tag::FootnoteDefinition(_) | Tag::DefinitionList)
                | Event::FootnoteReference(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
        )
    }) {
        CommonMarkViewer::new()
            .default_width(Some(ui.available_width().max(1.) as usize))
            .explicit_image_uri_scheme(true)
            .show(ui, cache, source);
        return;
    }

    let mut render = TextBlocks::default();
    for event in events {
        render.event(ui, event);
    }
    render.flush(ui);
}

#[derive(Default)]
struct TextBlocks {
    paragraph: Paragraph,
    lists: Vec<List>,
    quotes: usize,
}

struct List {
    next_number: Option<u64>,
    indent: f32,
    // A child paragraph, or the first paragraph of a loose item, consumes
    // this once. Additional paragraphs and wrapped rows keep the same indent.
    marker: Option<String>,
}

#[derive(Default)]
struct Paragraph {
    text: LayoutJob,
    title: Option<HeadingLevel>,
    strong: usize,
    italic: usize,
    strike: usize,
    link: Option<String>,
    links: Vec<LinkRun>,
    chars: usize,
}

struct LinkRun {
    chars: std::ops::Range<usize>,
    url: String,
}

impl Paragraph {
    fn size(&self) -> f32 {
        match self.title {
            Some(HeadingLevel::H1) => 21.,
            Some(HeadingLevel::H2) => 18.,
            Some(HeadingLevel::H3) => 16.,
            Some(_) => 14.5,
            None => BODY_SIZE,
        }
    }

    fn line_height(&self) -> f32 {
        self.title.map_or(BODY_LINE, |_| self.size() * 1.6)
    }

    fn append(&mut self, text: &str, code: bool) {
        let size = self.size();
        let link = self.link.as_deref();
        let format = TextFormat {
            font_id: if code {
                FontId::monospace(size)
            } else if self.strong > 0 || self.title.is_some() {
                heading(size)
            } else {
                FontId::proportional(size)
            },
            color: if link.is_some() { BLUE } else { TEXT },
            background: if code { BG } else { egui::Color32::TRANSPARENT },
            italics: self.italic > 0,
            underline: if link.is_some() {
                Stroke::new(1_f32, BLUE)
            } else {
                Stroke::NONE
            },
            strikethrough: if self.strike > 0 {
                Stroke::new(1_f32, MUTED)
            } else {
                Stroke::NONE
            },
            // One explicit line height for the entire paragraph (including
            // code, punctuation, bold CJK and Latin font fallback glyphs).
            line_height: Some(self.line_height()),
            valign: Align::Center,
            ..Default::default()
        };
        self.text.append(text, 0., format);
        let end = self.chars + text.chars().count();
        if let Some(url) = link {
            self.links.push(LinkRun {
                chars: self.chars..end,
                url: url.to_owned(),
            });
        }
        self.chars = end;
    }
}

impl TextBlocks {
    fn event(&mut self, ui: &mut Ui, event: Event<'_>) {
        match event {
            Event::Start(Tag::Paragraph) => self.flush(ui),
            Event::End(TagEnd::Paragraph) => self.flush(ui),
            Event::Start(Tag::Heading { level, .. }) => {
                self.flush(ui);
                self.paragraph.title = Some(level);
            }
            Event::End(TagEnd::Heading(_)) => self.flush(ui),
            Event::Start(Tag::List(number)) => {
                self.flush(ui);
                self.lists.push(List {
                    next_number: number,
                    indent: number.map_or(LIST_INDENT, |n| {
                        (n.to_string().len() as f32 * 8. + 12.).max(36.)
                    }),
                    marker: None,
                });
            }
            Event::End(TagEnd::List(_)) => {
                self.flush(ui);
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                self.flush(ui);
                if let Some(list) = self.lists.last_mut() {
                    list.marker = Some(if let Some(n) = &mut list.next_number {
                        let marker = format!("{n}.");
                        *n = n.saturating_add(1);
                        marker
                    } else {
                        "•".to_owned()
                    });
                }
            }
            Event::End(TagEnd::Item) => {
                self.flush(ui);
                if let Some(list) = self.lists.last_mut() {
                    list.marker = None;
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                self.flush(ui);
                self.quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.flush(ui);
                self.quotes = self.quotes.saturating_sub(1);
            }
            Event::TaskListMarker(checked) => {
                if let Some(list) = self.lists.last_mut() {
                    list.marker = Some(if checked { "☑" } else { "☐" }.into());
                }
            }
            Event::Start(Tag::Strong) => self.paragraph.strong += 1,
            Event::End(TagEnd::Strong) => {
                self.paragraph.strong = self.paragraph.strong.saturating_sub(1)
            }
            Event::Start(Tag::Emphasis) => self.paragraph.italic += 1,
            Event::End(TagEnd::Emphasis) => {
                self.paragraph.italic = self.paragraph.italic.saturating_sub(1)
            }
            Event::Start(Tag::Strikethrough) => self.paragraph.strike += 1,
            Event::End(TagEnd::Strikethrough) => {
                self.paragraph.strike = self.paragraph.strike.saturating_sub(1)
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.paragraph.link = Some(dest_url.into_string())
            }
            Event::End(TagEnd::Link) => self.paragraph.link = None,
            Event::Text(text) => self.paragraph.append(&text, false),
            Event::Code(text) => self.paragraph.append(&text, true),
            Event::SoftBreak => self.paragraph.append(" ", false),
            Event::HardBreak => self.paragraph.append("\n", false),
            Event::Rule => {
                self.flush(ui);
                ui.add_space(5.);
                ui.separator();
                ui.add_space(5.);
            }
            _ => {}
        }
    }

    fn flush(&mut self, ui: &mut Ui) {
        if self.paragraph.text.text.is_empty() {
            return;
        }
        let paragraph = std::mem::take(&mut self.paragraph);
        let marker = self.lists.last_mut().and_then(|list| list.marker.take());
        let list_indent: f32 = self.lists.iter().map(|list| list.indent).sum();
        let quotes = self.quotes;
        let width = ui.available_width().max(1.);
        let line_height = paragraph.line_height();
        let indent = (list_indent + quotes as f32 * QUOTE_INDENT).min((width - 36.).max(0.));
        // Compute wraps in a vertical child with exactly the remaining width.
        // The list marker is painted independently, not an inline text span;
        // every continuation row therefore shares the same left edge.
        let draw = |ui: &mut Ui| {
            let links = paragraph.links;
            let mut job = paragraph.text;
            job.wrap.max_width = ui.available_width().max(1.);
            let galley = ui.painter().layout_job(job);
            let mut label = egui::Label::new(galley.clone()).selectable(true);
            if !links.is_empty() {
                label = label.sense(Sense::click());
            }
            let response = ui.add(label);
            if let Some(pointer) = response.hover_pos() {
                let point = pointer - response.rect.min;
                let mut index = 0;
                let mut hovered = None;
                for row in &galley.rows {
                    if point.y >= row.rect.min.y && point.y <= row.rect.max.y {
                        if let Some(glyph_offset) = row
                            .glyphs
                            .iter()
                            .position(|g| point.x >= g.pos.x && point.x < g.max_x())
                        {
                            hovered = links
                                .iter()
                                .find(|link| link.chars.contains(&(index + glyph_offset)));
                        }
                        break;
                    }
                    index += row.glyphs.len() + usize::from(row.ends_with_newline);
                }
                if let Some(link) = hovered {
                    let clicked = response.clicked();
                    // Links are opened only by the user's explicit click.
                    // Disallow executable/custom protocols in model output.
                    response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(&link.url);
                    if clicked && link_allowed(&link.url) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&link.url));
                    }
                }
            }
        };
        if indent > 0. {
            let row = ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                let (space, _) =
                    ui.allocate_exact_size(Vec2::new(indent, line_height), Sense::hover());
                if let Some(marker) = marker {
                    if marker == "•" {
                        ui.painter().circle_filled(
                            egui::pos2(space.right() - 10., space.top() + line_height * 0.5 - 1.),
                            2.5,
                            TEXT,
                        );
                    } else {
                        ui.painter().with_clip_rect(space).text(
                            egui::pos2(space.right() - 6., space.top() + line_height * 0.5 - 1.),
                            egui::Align2::RIGHT_CENTER,
                            marker,
                            FontId::proportional(BODY_SIZE),
                            TEXT,
                        );
                    }
                }
                ui.allocate_ui_with_layout(
                    Vec2::new((width - indent).max(1.), 0.),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width((width - indent).max(1.));
                        draw(ui);
                    },
                );
            });
            for quote in 0..quotes.min((indent / QUOTE_INDENT).floor() as usize) {
                let x = row.response.rect.left() + 3. + quote as f32 * QUOTE_INDENT;
                ui.painter().line_segment(
                    [
                        egui::pos2(x, row.response.rect.top() + 2.),
                        egui::pos2(x, row.response.rect.bottom() - 2.),
                    ],
                    Stroke::new(1.5_f32, LINE),
                );
            }
        } else {
            draw(ui);
        }
    }
}

fn link_allowed(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "mailto"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, Pos2, RawInput, Rect, Shape};

    fn collect_texts(shape: &Shape, texts: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            Shape::Text(t) => texts.push(t.clone()),
            Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_texts(shape, texts);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn mixed_inline_spans_share_paragraph_and_wrapped_list_indent_at_dpi() {
        let contents = "开始 ABC `HTTP 200` **加粗 XYZ** 后续内容需要换行并且全部对齐。".repeat(3);
        let markdown = format!("普通段落\n\n- {contents}\n- 第二项\n");
        for scale in [1., 1.5, 2.] {
            for width in [300., 1024.] {
                let ctx = Context::default();
                crate::theme::configure(&ctx);
                let mut cache = CommonMarkCache::default();
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.))),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| render_text_blocks(ui, &mut cache, &markdown));
                });
                let mut texts = vec![];
                for shape in &out.shapes {
                    collect_texts(&shape.shape, &mut texts);
                }
                let ordinary = texts
                    .iter()
                    .find(|t| t.galley.text() == "普通段落")
                    .unwrap();
                let list = texts
                    .iter()
                    .find(|t| t.galley.text().starts_with("开始 ABC HTTP 200 加粗 XYZ"))
                    .unwrap();
                let second = texts.iter().find(|t| t.galley.text() == "第二项").unwrap();
                assert_eq!(
                    list.galley.text(),
                    contents.replace('`', "").replace("**", "")
                );
                assert!(list
                    .galley
                    .job
                    .sections
                    .iter()
                    .any(|s| s.format.font_id.family == egui::FontFamily::Monospace));
                assert!(list
                    .galley
                    .job
                    .sections
                    .iter()
                    .any(|s| s.format.font_id == heading(BODY_SIZE)));
                assert!(list
                    .galley
                    .job
                    .sections
                    .iter()
                    .all(|s| s.format.line_height == Some(BODY_LINE)
                        && s.format.valign == Align::Center));
                assert!(
                    list.pos.x > ordinary.pos.x + 10.,
                    "marker has reserved space"
                );
                assert!(
                    (list.pos.x - second.pos.x).abs() < 1.,
                    "list body alignment"
                );
                if width < 400. {
                    assert!(list.galley.rows.len() > 1);
                }
                for row in &list.galley.rows {
                    assert!(
                        (row.rect.min.x - list.galley.rows[0].rect.min.x).abs() <= 1.,
                        "hanging indent"
                    );
                    assert!(
                        (row.rect.height() - BODY_LINE).abs() < 1.,
                        "uniform line height"
                    );
                    assert!(list.pos.x + row.rect.max.x <= width + 1.);
                }
            }
        }
    }

    #[test]
    fn link_protocols_require_explicit_safe_uri() {
        assert!(link_allowed("https://example.com"));
        assert!(link_allowed("mailto:user@example.com"));
        assert!(!link_allowed("file:///C:/foo.exe"));
        assert!(!link_allowed("javascript:alert(1)"));
        assert!(!link_allowed("custom-app:open"));
    }
}
