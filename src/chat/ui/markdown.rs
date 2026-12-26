//! Offset-based CommonMark/GFM rendering with native code blocks and tables.
use crate::chat::abbrev;
use crate::theme::{heading, BG, LINE, MUTED, TEXT};
use eframe::egui::{
    self, Align, Color32, FontId, Frame, Layout, Rect, RichText, Sense, Stroke, Vec2,
};
use egui_commonmark::CommonMarkCache;
// Render wide GFM tables and code blocks ourselves. Parser offsets avoid
// interpreting literal code as Markdown.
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
    let mut offset = 0;
    let ordinary = |ui: &mut egui::Ui, cache: &mut CommonMarkCache, chunk: &str| {
        if !chunk.trim().is_empty() {
            super::markdown_text::render_text_blocks(ui, cache, chunk);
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
    let (shown, truncated) = code_preview(code);
    Frame::new()
        .fill(BG)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(7)
        .show(ui, |ui| {
            // Two-tone code card: a compact copy header, then reflowing body.
            // Inner content stays at the available card width at every DPI.
            ui.set_min_width((width - 2.).max(14.));
            ui.set_max_width((width - 2.).max(14.));
            ui.spacing_mut().item_spacing.y = 0.;
            Frame::new()
                .fill(Color32::from_rgb(240, 240, 238))
                .corner_radius(egui::CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(egui::Margin::symmetric(10, 5))
                .show(ui, |ui| {
                    ui.set_width((width - 22.).max(12.));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(abbrev(language, 30)).size(12.).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("复制").size(11.).color(MUTED))
                                        .frame(false),
                                )
                                .on_hover_text("复制完整代码")
                                .clicked()
                            {
                                ui.ctx().copy_text(code.to_owned());
                            }
                        });
                    });
                });
            ui.separator();
            Frame::new()
                .inner_margin(egui::Margin::symmetric(10, 9))
                .show(ui, |ui| {
                    ui.set_width((width - 22.).max(12.));
                    let mut job = egui::text::LayoutJob::simple(
                        shown,
                        FontId::monospace(12.5),
                        TEXT,
                        ui.available_width().max(1.),
                    );
                    job.wrap.break_anywhere = true;
                    ui.push_id(("chat-code", index), |ui| {
                        let galley = ui.painter().layout_job(job);
                        ui.add(egui::Label::new(galley).selectable(true));
                    });
                    if truncated {
                        ui.label(
                            RichText::new("代码预览已截断，点击复制获取完整代码")
                                .size(11.)
                                .color(MUTED),
                        );
                    }
                });
        });
}

// Avoid enormous horizontal galleys (for example a single generated JSON line)
// and giant code meshes. The original code is always copied, not this preview.
fn code_preview(code: &str) -> (String, bool) {
    let source = code.strip_suffix('\n').unwrap_or(code);
    let mut lines = source.split('\n');
    let mut output = String::new();
    let mut truncated = false;
    for i in 0..180 {
        let Some(line) = lines.next() else {
            break;
        };
        if i > 0 {
            output.push('\n');
        }
        let preview = abbrev(line, 1000);
        truncated |= line.chars().nth(1000).is_some();
        output.push_str(&preview);
    }
    truncated |= lines.next().is_some();
    (output, truncated)
}

fn render_gfm_table(ui: &mut egui::Ui, index: usize, text: &str) {
    use egui::text::{LayoutJob, TextFormat};
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    // More cells would create enormous tables and off-screen meshes on each frame.
    // Keep a bounded preview while retaining the exact Markdown for copy.
    const MAX_ROWS: usize = 96;
    const MAX_COLS: usize = 24;
    const MAX_CELL_BYTES: usize = 1200;
    let mut truncated = false;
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
                  code: bool,
                  truncated: &mut bool| {
        let remaining = MAX_CELL_BYTES.saturating_sub(job.text.len());
        if remaining == 0 {
            *truncated = true;
            return;
        }
        let mut end = t.len().min(remaining);
        while !t.is_char_boundary(end) {
            end -= 1;
        }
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
            valign: Align::Center,
            ..Default::default()
        };
        job.append(&t[..end], 0., fmt.clone());
        if end < t.len() {
            *truncated = true;
            job.append("…", 0., fmt);
        }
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
                if row.len() < MAX_COLS {
                    row.push(std::mem::take(&mut cell));
                } else {
                    truncated = true;
                }
                active = false;
            }
            Event::End(TagEnd::TableHead) => {
                header = false;
                if !row.is_empty() {
                    if rows.len() < MAX_ROWS {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        truncated = true;
                        row.clear();
                    }
                }
            }
            Event::End(TagEnd::TableRow) => {
                if !row.is_empty() {
                    if rows.len() < MAX_ROWS {
                        rows.push(std::mem::take(&mut row));
                    } else {
                        truncated = true;
                        row.clear();
                    }
                }
            }
            Event::Start(Tag::Strong) => strong = true,
            Event::End(TagEnd::Strong) => strong = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Strikethrough) => strike = true,
            Event::End(TagEnd::Strikethrough) => strike = false,
            Event::Text(t) if active => append(
                &mut cell,
                &t,
                header,
                strong,
                italic,
                strike,
                false,
                &mut truncated,
            ),
            Event::Code(t) if active => append(
                &mut cell,
                &t,
                header,
                strong,
                italic,
                strike,
                true,
                &mut truncated,
            ),
            Event::SoftBreak | Event::HardBreak if active => append(
                &mut cell,
                "\n",
                header,
                strong,
                italic,
                strike,
                false,
                &mut truncated,
            ),
            _ => {}
        }
    }
    if !row.is_empty() {
        if rows.len() < MAX_ROWS {
            rows.push(row);
        } else {
            truncated = true;
        }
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
    if truncated {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("表格预览已截断").size(11.).color(MUTED));
            if ui
                .add(
                    egui::Button::new(RichText::new("复制完整表格").size(11.).color(MUTED))
                        .frame(false),
                )
                .clicked()
            {
                ui.ctx().copy_text(text.to_owned());
            }
        });
    }
    let avail = ui.available_width().max(64.);
    fit_table_widths(&mut widths, avail);
    let w: f32 = widths.iter().sum();
    let laid: Vec<_> = rows
        .iter()
        .map(|row| {
            let mut galleys = vec![];
            let mut height = 29_f32;
            for (i, cell) in row.iter().enumerate() {
                let mut cell = cell.clone();
                cell.wrap.max_width = (widths[i] - 18.).max(25.);
                cell.wrap.break_anywhere = true;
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

// Distribute the spare area on wide panels and contract preferred column
// widths on narrow ones, while keeping a readable minimum. Reserve horizontal
// scrolling for truly wide tables with more columns than can reasonably fit.
fn fit_table_widths(widths: &mut [f32], available: f32) {
    const MIN_COL: f32 = 64.;
    let min_total = MIN_COL * widths.len() as f32;
    let preferred: f32 = widths.iter().sum();
    if preferred < available {
        let extra = (available - preferred) / widths.len() as f32;
        for width in widths {
            *width += extra;
        }
    } else if preferred > min_total {
        let scale = ((available - min_total) / (preferred - min_total)).clamp(0., 1.);
        for width in widths {
            *width = MIN_COL + (*width - MIN_COL) * scale;
        }
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    #[test]
    fn table_columns_fit_available_width_until_minimum_requires_scrolling() {
        for available in [150., 360., 1200.] {
            let mut widths = vec![64., 200., 224.];
            fit_table_widths(&mut widths, available);
            assert!(widths.iter().all(|w| *w >= 64.));
            assert!((widths.iter().sum::<f32>() - available.max(192.)).abs() < 0.01);
        }
    }

    #[test]
    fn long_code_lines_wrap_to_native_available_width_without_changing_copy_source() {
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let code = format!("  {}\n", "abcdefgh0123456789".repeat(30));
        for width in [300., 1100.] {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(width, 1400.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| {
                            render_code_block(ui, 0, "json", &code);
                        })
                        .inner
                },
            );
            fn find_code(shape: &egui::Shape) -> Option<&egui::epaint::TextShape> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with("  abcdefgh") => Some(t),
                    egui::Shape::Vec(v) => v.iter().find_map(find_code),
                    _ => None,
                }
            }
            let rendered = out.shapes.iter().find_map(|s| find_code(&s.shape)).unwrap();
            assert_eq!(rendered.galley.text(), code.trim_end_matches('\n'));
            assert!(rendered.galley.rows.len() > 1);
            assert!(rendered.pos.x + rendered.galley.size().x <= width);
        }
    }

    #[test]
    fn huge_code_preview_caps_lines_and_unicode_columns() {
        let source = format!("{}\n{}", "测🙂".repeat(5_000), "x\n".repeat(1_000));
        let (preview, truncated) = code_preview(&source);
        assert!(truncated);
        assert!(preview.lines().count() <= 180);
        assert!(preview.lines().all(|line| line.chars().count() <= 1001));
        assert_eq!(code_preview("abc\ndef\n"), ("abc\ndef".into(), false));
    }
}
