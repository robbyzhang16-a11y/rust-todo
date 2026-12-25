//! Offset-based CommonMark/GFM rendering with native code blocks and tables.
use crate::chat::abbrev;
use crate::theme::{heading, BG, LINE, MUTED, TEXT};
use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, Vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
// Render wide GFM tables and code blocks ourselves. Ordinary Markdown keeps
// the existing renderer. Parser offsets avoid interpreting literal code as Markdown.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::chat) enum MarkdownBlock {
    Table,
    Code { language: String, code: String },
}
pub(in crate::chat) fn markdown_blocks(text: &str) -> Vec<(std::ops::Range<usize>, MarkdownBlock)> {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
    let mut blocks = vec![];
    let mut active: Option<(usize, MarkdownBlock)> = None;
    for (event, range) in Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(_)) => active = Some((range.start, MarkdownBlock::Table)),
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("代码").to_owned()
                    }
                    CodeBlockKind::Indented => "代码".into(),
                };
                active = Some((
                    range.start,
                    MarkdownBlock::Code {
                        language,
                        code: String::new(),
                    },
                ));
            }
            Event::Text(t) => {
                if let Some((_, MarkdownBlock::Code { code, .. })) = active.as_mut() {
                    code.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, MarkdownBlock::Code { code, .. })) = active.as_mut() {
                    code.push('\n');
                }
            }
            Event::End(TagEnd::Table) | Event::End(TagEnd::CodeBlock) => {
                if let Some((start, block)) = active.take() {
                    blocks.push((start..range.end, block));
                }
            }
            _ => {}
        }
    }
    blocks
}
pub(super) fn render_markdown(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str) {
    let width = ui.available_width().max(60.);
    let mut offset = 0;
    let ordinary = |ui: &mut egui::Ui, cache: &mut CommonMarkCache, chunk: &str| {
        if !chunk.trim().is_empty() {
            CommonMarkViewer::new()
                .default_width(Some(width as usize))
                .explicit_image_uri_scheme(true)
                .show(ui, cache, chunk);
        }
    };
    for (i, (range, block)) in markdown_blocks(text).into_iter().enumerate() {
        if range.start < offset || range.end > text.len() {
            continue;
        }
        ordinary(ui, cache, &text[offset..range.start]);
        match block {
            MarkdownBlock::Table => render_gfm_table(ui, i, &text[range.clone()]),
            MarkdownBlock::Code { language, code } => render_code_block(ui, i, &language, &code),
        }
        offset = range.end;
        ui.add_space(6.);
    }
    ordinary(ui, cache, &text[offset..]);
}
pub(in crate::chat) fn render_code_block(
    ui: &mut egui::Ui,
    index: usize,
    language: &str,
    code: &str,
) {
    let width = ui.available_width().max(36.);
    Frame::new()
        .fill(Color32::from_rgb(245, 245, 243))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_min_width((width - 22.).max(14.));
            ui.set_max_width((width - 22.).max(14.));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(abbrev(language, 30))
                        .monospace()
                        .size(12.)
                        .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copy = ui
                        .add(
                            egui::Button::new(RichText::new("复制").size(11.).color(MUTED))
                                .frame(false),
                        )
                        .on_hover_text("复制完整代码");
                    if copy.clicked() {
                        ui.ctx().copy_text(code.to_owned());
                    }
                });
            });
            ui.add_space(5.);
            let avail = ui.available_width();
            egui::ScrollArea::horizontal()
                .id_salt(("chat-code", index))
                .auto_shrink([false, true])
                .max_width(avail)
                .show(ui, |ui| {
                    // A trailing LF is part of the clipboard text but not an extra
                    // empty visible row. Keep all other whitespace and line breaks.
                    let shown = code.strip_suffix('\n').unwrap_or(code);
                    ui.add(
                        egui::Label::new(RichText::new(shown).monospace().size(12.5).color(TEXT))
                            .extend()
                            .selectable(true),
                    );
                });
        });
}
fn render_gfm_table(ui: &mut egui::Ui, index: usize, text: &str) {
    use egui::text::{LayoutJob, TextFormat};
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut rows: Vec<Vec<LayoutJob>> = vec![];
    let mut row = vec![];
    let mut cell = LayoutJob::default();
    let mut header = false;
    let mut strong = false;
    let mut italic = false;
    let mut strike = false;
    let mut active = false;
    let append = |job: &mut LayoutJob,
                  t: &str,
                  header: bool,
                  strong: bool,
                  italic: bool,
                  strike: bool,
                  code: bool| {
        let fmt = TextFormat {
            font_id: if header || strong {
                heading(12.5)
            } else if code {
                FontId::monospace(12.5)
            } else {
                FontId::proportional(12.5)
            },
            color: TEXT,
            italics: italic,
            strikethrough: if strike {
                Stroke::new(1_f32, MUTED)
            } else {
                Stroke::NONE
            },
            background: if code { BG } else { Color32::TRANSPARENT },
            line_height: Some(19.),
            ..Default::default()
        };
        job.append(t, 0., fmt);
    };
    for ev in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH) {
        match ev {
            Event::Start(Tag::TableHead) => header = true,
            Event::Start(Tag::TableCell) => {
                cell = LayoutJob::default();
                active = true;
                strong = false;
                italic = false;
                strike = false;
            }
            Event::End(TagEnd::TableCell) => {
                row.push(std::mem::take(&mut cell));
                active = false;
            }
            Event::End(TagEnd::TableHead) => {
                header = false;
                if !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                }
            }
            Event::End(TagEnd::TableRow) => {
                if !row.is_empty() {
                    rows.push(std::mem::take(&mut row));
                }
            }
            Event::Start(Tag::Strong) => strong = true,
            Event::End(TagEnd::Strong) => strong = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Strikethrough) => strike = true,
            Event::End(TagEnd::Strikethrough) => strike = false,
            Event::Text(t) if active => {
                append(&mut cell, &t, header, strong, italic, strike, false)
            }
            Event::Code(t) if active => append(&mut cell, &t, header, strong, italic, strike, true),
            Event::SoftBreak | Event::HardBreak if active => {
                append(&mut cell, "\n", header, strong, italic, strike, false)
            }
            _ => {}
        }
    }
    if !row.is_empty() {
        rows.push(row);
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        return;
    }
    let mut widths = vec![64_f32; cols];
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            let measured = ui.painter().layout_job(cell.clone()).size().x;
            widths[i] = widths[i].max((measured + 18.).clamp(64., 224.));
        }
    }
    let avail = ui.available_width().max(64.);
    let sum: f32 = widths.iter().sum();
    if sum < avail {
        for w in &mut widths {
            *w += (avail - sum) / cols as f32;
        }
    }
    let w: f32 = widths.iter().sum();
    let laid: Vec<_> = rows
        .iter()
        .map(|row| {
            let mut galleys = vec![];
            let mut height = 29_f32;
            for (i, cell) in row.iter().enumerate() {
                let mut cell = cell.clone();
                cell.wrap.max_width = (widths[i] - 18.).max(25.);
                let galley = ui.painter().layout_job(cell);
                height = height.max(galley.size().y + 14.);
                galleys.push(galley);
            }
            (height, galleys)
        })
        .collect();
    let h: f32 = laid.iter().map(|r| r.0).sum();
    egui::ScrollArea::horizontal()
        .id_salt(("gfm-wide", index))
        .auto_shrink([false, true])
        .max_width(avail)
        .show(ui, |ui| {
            let (r, response) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
            let p = ui.painter();
            p.rect_filled(r, 6., Color32::WHITE);
            if let Some((header_height, _)) = laid.first() {
                p.rect_filled(
                    Rect::from_min_size(r.min, Vec2::new(w, *header_height)),
                    egui::CornerRadius {
                        nw: 6,
                        ne: 6,
                        sw: 0,
                        se: 0,
                    },
                    Color32::from_rgb(246, 246, 244),
                );
            }
            let mut y = r.top();
            for (row_idx, (height, galleys)) in laid.iter().enumerate() {
                if row_idx > 0 {
                    p.line_segment(
                        [egui::pos2(r.left(), y), egui::pos2(r.right(), y)],
                        Stroke::new(1_f32, LINE),
                    );
                }
                let mut x = r.left();
                for (col, galley) in galleys.iter().enumerate() {
                    let cell_rect = Rect::from_min_size(
                        egui::pos2(x + 9., y + 5.),
                        Vec2::new((widths[col] - 18.).max(20.), height - 10.),
                    );
                    p.with_clip_rect(cell_rect).galley(
                        egui::pos2(x + 9., y + (height - galley.size().y) / 2.),
                        galley.clone(),
                        TEXT,
                    );
                    x += widths[col];
                }
                y += height;
            }
            let mut x = r.left();
            for width in widths.iter().take(cols - 1) {
                x += width;
                p.line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    Stroke::new(1_f32, LINE),
                );
            }
            p.rect_stroke(r, 6., Stroke::new(1_f32, LINE), egui::StrokeKind::Inside);
            response.context_menu(|ui| {
                if ui.button("复制 Markdown 表格").clicked() {
                    ui.ctx().copy_text(text.to_owned());
                    ui.close_menu();
                }
            });
        });
}

// Shift+Enter inserts a newline. Plain Enter sends, but never send when an IME
// candidate is being composed or committed (Chinese/Japanese input).
