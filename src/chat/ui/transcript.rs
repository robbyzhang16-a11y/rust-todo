//! Compact conversation transcript: user messages, assistant Markdown and grouped activity.
use super::{
    chat_column,
    markdown::render_markdown,
    widgets::{
        activity_group, legacy_tool_trace, reference_label, reference_tooltip, task_card,
        tool_details, tool_row, user_message,
    },
};
use crate::chat::{history::ChatLine, ChatPanel};
use crate::theme::{action_button, heading, quiet_button, BLUE, MUTED, SELECT_ROW, TEXT};
use eframe::egui::{self, Context, Frame, RichText, TextEdit};
use egui_commonmark::CommonMarkCache;

const HISTORY_PAGE: usize = 32;
const VIEWPORT_OVERSCAN: f32 = 100.;

#[derive(Clone, Default)]
struct TranscriptWindow {
    // A historical page is anchored by message index, not "N from latest".
    // Incoming background/streaming events must not move the user's page.
    end: Option<usize>,
}

#[derive(Clone, Default)]
struct RowMeasurements {
    width: f32,
    total: usize,
    heights: std::collections::HashMap<usize, f32>,
}

fn measured_row(
    ui: &mut egui::Ui,
    measurements: &mut RowMeasurements,
    index: usize,
    force: bool,
    render: impl FnOnce(&mut egui::Ui),
) {
    let top = ui.cursor().min.y;
    let clip = ui.clip_rect().expand(VIEWPORT_OVERSCAN);
    if let Some(&height) = measurements.heights.get(&index).filter(|_| !force) {
        if top > clip.max.y || top + height < clip.min.y {
            // Preserve the measured cursor advance (including spacing), but
            // don't create Markdown layouts, shapes or interactive widgets.
            ui.add_space(height);
            return;
        }
    }
    ui.push_id(("history-row", index), render);
    let height = ui.cursor().min.y - top;
    if height.is_finite() && height >= 0. {
        measurements.heights.insert(index, height);
    }
}

// Keep exceptionally large model/tool output from generating unbounded egui
// shapes in a single frame. All original text stays in session history.
const MESSAGE_PAGE_BYTES: usize = 24 * 1024;

impl ChatPanel {
    pub(super) fn show_transcript(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        let mut edit_index = None;
        let mut edit_cancel = false;
        let mut edit_submit = false;
        let total = self.log.lines.len();
        let can_edit = !self.busy() && !self.log_error;
        let page_key = ui.make_persistent_id(("history-page-v2", self.active_id));
        let mut window = ui
            .data(|d| d.get_temp::<TranscriptWindow>(page_key))
            .unwrap_or_default();
        if window.end.is_some_and(|end| end >= total) {
            window.end = None;
        }
        let mut end = window.end.unwrap_or(total);
        let mut start = end.saturating_sub(HISTORY_PAGE);
        if total > HISTORY_PAGE || window.end.is_some() {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(start > 0, quiet_button("显示更早消息"))
                    .clicked()
                {
                    window.end = Some(start);
                }
                if ui
                    .add_enabled(window.end.is_some(), quiet_button("较新消息"))
                    .clicked()
                {
                    let next = end.saturating_add(HISTORY_PAGE);
                    window.end = (next < total).then_some(next);
                }
                if window.end.is_some() && ui.add(quiet_button("返回最新")).clicked() {
                    window.end = None;
                }
                ui.label(
                    RichText::new(format!("{}–{} / {}", start + 1, end, total))
                        .size(11.)
                        .color(MUTED),
                );
            });
            ui.data_mut(|d| d.insert_temp(page_key, window.clone()));
            end = window.end.unwrap_or(total);
            start = end.saturating_sub(HISTORY_PAGE);
        }
        egui::ScrollArea::vertical()
            .id_salt(("chat-history", self.active_id, window.end))
            .auto_shrink([false, false])
            .stick_to_bottom(window.end.is_none())
            .max_height(ui.available_height().max(0.))
            .show(ui, |ui| {
                chat_column(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.;
                    if self.log.lines.is_empty() {
                        ui.add_space(18.);
                        ui.label(
                            RichText::new("有什么可以帮你？")
                                .font(heading(16.))
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new("查询任务、整理笔记，或直接提问。")
                                .size(12.)
                                .color(MUTED),
                        );
                    }
                    // Culling is based on measured variable row heights, not
                    // a fixed-height estimate. Only bounded pages are measured,
                    // then clipped rows reserve space without laying out Markdown.
                    let key = ui.make_persistent_id(("transcript-measure", self.active_id));
                    let mut measurements = ui
                        .data(|d| d.get_temp::<RowMeasurements>(key))
                        .unwrap_or_default();
                    let width = ui.available_width();
                    if (measurements.width - width).abs() > 0.5 || total < measurements.total {
                        measurements.width = width;
                        measurements.heights.clear();
                    }
                    measurements.total = total;
                    // Keep only this page plus most recent rows, bounding the
                    // cache as a conversation grows or visits old pages.
                    measurements.heights.retain(|i, _| *i >= start && *i < end);
                    let mut cards = vec![];
                    let mut index = start;
                    while index < end {
                        let line = &self.log.lines[index];
                        if line.role == "user" {
                            cards.clear();
                            let editing = self.editing.as_ref().is_some_and(|e| e.index == index);
                            measured_row(ui, &mut measurements, index, editing, |ui| {
                                ui.add_space(11.);
                                if let Some(edit) =
                                    self.editing.as_mut().filter(|e| e.index == index)
                                {
                                    Frame::new()
                                        .fill(SELECT_ROW)
                                        .corner_radius(8)
                                        .inner_margin(8)
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new("编辑消息").size(12.).color(BLUE),
                                            );
                                            ui.add(
                                                TextEdit::multiline(&mut edit.text)
                                                    .desired_width(f32::INFINITY)
                                                    .desired_rows(3),
                                            );
                                            for reference in &line.references {
                                                ui.label(
                                                    RichText::new(reference_label(reference))
                                                        .size(11.)
                                                        .color(BLUE),
                                                )
                                                .on_hover_text(reference_tooltip(reference));
                                            }
                                            ui.label(
                                            RichText::new(
                                                "重新生成将替换此后的对话；已执行的操作不会撤销。",
                                            )
                                            .size(11.)
                                            .color(MUTED),
                                        );
                                            ui.horizontal(|ui| {
                                                edit_cancel =
                                                    ui.add(quiet_button("取消")).clicked();
                                                edit_submit = ui
                                                    .add_enabled(
                                                        !edit.text.trim().is_empty()
                                                            || !line.references.is_empty(),
                                                        action_button("重新生成"),
                                                    )
                                                    .clicked();
                                            });
                                        });
                                } else if user_message(ui, line, can_edit) {
                                    edit_index = Some(index);
                                }
                            });
                            index += 1;
                        } else if line.role == "tool" {
                            let group_end = self.log.lines[index..end]
                                .iter()
                                .take_while(|l| l.role == "tool")
                                .count()
                                + index;
                            let group = &self.log.lines[index..group_end];
                            // Cards must be collected even when the activity
                            // widgets themselves are outside the viewport.
                            cards.extend(
                                group
                                    .iter()
                                    .filter_map(|line| line.trace.as_ref()?.task.clone()),
                            );
                            measured_row(ui, &mut measurements, index, group_end == total, |ui| {
                                ui.add_space(4.);
                                render_activity(
                                    ui,
                                    self.active_id,
                                    index,
                                    group,
                                    &mut self.expanded_tools,
                                    &self.run_diagnostics,
                                );
                            });
                            index = group_end;
                        } else {
                            measured_row(ui, &mut measurements, index, false, |ui| {
                                ui.add_space(7.);
                                ui.push_id(("chat-md", index), |ui| {
                                    render_message(ui, &mut self.md_cache, &line.text, false);
                                    if ui
                                        .add(quiet_button("复制"))
                                        .on_hover_text("复制完整 Markdown 回复")
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(line.text.clone());
                                    }
                                });
                                for card in &cards {
                                    if task_card(ui, card).clicked() {
                                        self.open_task = Some(card.id);
                                    }
                                }
                            });
                            cards.clear();
                            index += 1;
                        }
                    }
                    if window.end.is_none() && !self.streaming.is_empty() {
                        ui.add_space(7.);
                        ui.push_id("stream-md", |ui| {
                            render_message(ui, &mut self.md_cache, &self.streaming, true)
                        });
                    }
                    for card in cards.drain(..) {
                        if task_card(ui, &card).clicked() {
                            self.open_task = Some(card.id);
                        }
                    }
                    ui.add_space(7.);
                    ui.data_mut(|d| d.insert_temp(key, measurements));
                });
            });
        if edit_cancel {
            self.editing = None;
        }
        if let Some(index) = edit_index {
            self.begin_edit(index);
        }
        if edit_submit {
            self.regenerate(ctx);
        }
    }
}

fn render_activity(
    ui: &mut egui::Ui,
    session: u64,
    first: usize,
    lines: &[ChatLine],
    expanded_tools: &mut std::collections::HashSet<usize>,
    diagnostics: &crate::chat::run_diagnostics::RunDiagnostics,
) {
    let group_key = ui.make_persistent_id(("activity-group", session, first));
    let running_command = lines.iter().any(|l| {
        l.trace
            .as_ref()
            .is_some_and(|t| t.name == "Codex · Bash" && t.state == "running")
    });
    let mut show = true;
    if lines.len() > 4 {
        show = ui
            .data(|d| d.get_temp::<bool>(group_key))
            .unwrap_or(running_command);
        if activity_group(ui, lines, show).clicked() {
            show = !show;
            ui.data_mut(|d| d.insert_temp(group_key, show));
        }
    }
    if !show {
        return;
    }
    for (offset, line) in lines.iter().enumerate() {
        let index = first + offset;
        if let Some(trace) = &line.trace {
            let command = trace.name == "Codex · Bash";
            let running = command && trace.state == "running";
            let command_key = ui.make_persistent_id(("live-command-expanded", session, index));
            let mut expanded = if command {
                ui.data(|d| d.get_temp::<bool>(command_key))
                    .unwrap_or(expanded_tools.contains(&index))
            } else {
                expanded_tools.contains(&index)
            };
            let duration = diagnostics.call_duration(&trace.call_id);
            if tool_row(ui, trace, expanded, true, duration.as_deref()).clicked() {
                expanded = !expanded;
                if command {
                    ui.data_mut(|d| d.insert_temp(command_key, expanded));
                }
                if expanded {
                    expanded_tools.insert(index);
                } else {
                    expanded_tools.remove(&index);
                }
            }
            if expanded {
                if running {
                    render_live_command(ui, index, trace);
                } else {
                    tool_details(ui, index, trace);
                }
            }
        } else {
            let legacy = legacy_tool_trace(&line.text);
            tool_row(ui, &legacy, false, false, None);
        }
    }
}

/// Stream a bounded tail in a small inner viewport, with exact captured
/// output available for copying. Never lay out the entire growing buffer.
fn render_live_command(ui: &mut egui::Ui, index: usize, trace: &crate::chat::history::ToolTrace) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("实时命令输出").color(BLUE).size(11.));
        if !trace.result.is_empty() && ui.add(quiet_button("复制输出")).clicked() {
            ui.ctx().copy_text(trace.result.clone());
        }
    });
    let mut start = trace.result.len().saturating_sub(8000);
    while !trace.result.is_char_boundary(start) {
        start += 1;
    }
    egui::ScrollArea::vertical()
        .id_salt(("live-command-output", index))
        .max_height(148.)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            if trace.result.is_empty() {
                ui.label(RichText::new("等待命令输出…").color(MUTED).size(11.));
            } else {
                ui.add(
                    egui::Label::new(RichText::new(&trace.result[start..]).monospace().size(12.))
                        .wrap()
                        .selectable(true),
                );
            }
        });
}

/// UTF-8-safe page boundaries. Cut at a nearby line break when possible.
fn page_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    if text.len() <= MESSAGE_PAGE_BYTES {
        return vec![0..text.len()];
    }
    let mut pages = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + MESSAGE_PAGE_BYTES).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len() {
            let min = start + MESSAGE_PAGE_BYTES / 2;
            if let Some(line) = text[start..end]
                .rfind('\n')
                .map(|p| start + p + 1)
                .filter(|p| *p >= min)
            {
                end = line;
            }
        }
        pages.push(start..end);
        start = end;
    }
    pages
}

fn render_message(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str, tail: bool) {
    let pages = page_ranges(text);
    if pages.len() == 1 {
        render_markdown(ui, cache, text);
        return;
    }
    // Page over very long messages rather than rendering all of them at once.
    let key = ui.make_persistent_id("message-page");
    let mut page = ui
        .data(|d| d.get_temp::<usize>(key))
        .unwrap_or(if tail { pages.len() - 1 } else { 0 })
        .min(pages.len() - 1);
    let selected = page;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("长消息预览 · {}/{}", page + 1, pages.len()))
                .size(11.)
                .color(MUTED),
        );
        if ui.add_enabled(page > 0, quiet_button("上一段")).clicked() {
            page -= 1;
        }
        if ui
            .add_enabled(page + 1 < pages.len(), quiet_button("下一段"))
            .clicked()
        {
            page += 1;
        }
        if ui.add(quiet_button("复制全文")).clicked() {
            ui.ctx().copy_text(text.to_owned());
        }
    });
    if selected != page {
        ui.data_mut(|d| d.insert_temp(key, page));
    }
    ui.push_id(page, |ui| {
        render_markdown(ui, cache, &text[pages[page].clone()])
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_multibyte_messages_have_bounded_lossless_pages() {
        let text = "文本🙂\n".repeat(20_000);
        let ranges = page_ranges(&text);
        assert!(ranges.len() > 1);
        assert!(ranges.iter().all(|r| r.len() <= MESSAGE_PAGE_BYTES
            && text.is_char_boundary(r.start)
            && text.is_char_boundary(r.end)));
        let restored: String = ranges.into_iter().map(|r| &text[r]).collect();
        assert_eq!(restored, text);
    }
    #[test]
    fn measured_rows_skip_offscreen_layout_without_collapsing_scroll_extent() {
        let ctx = Context::default();
        let mut measured = RowMeasurements::default();
        let mut runs = Vec::new();
        let mut heights = Vec::new();
        for _ in 0..3 {
            let mut count = 0;
            let mut extent = 0.;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 250.),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(200.)
                            .show(ui, |ui| {
                                let top = ui.cursor().min.y;
                                for i in 0..HISTORY_PAGE {
                                    measured_row(ui, &mut measured, i, false, |ui| {
                                        count += 1;
                                        ui.allocate_exact_size(
                                            egui::vec2(300., 35. + i as f32),
                                            egui::Sense::hover(),
                                        );
                                    });
                                }
                                extent = ui.cursor().min.y - top;
                            });
                    });
                },
            );
            runs.push(count);
            heights.push(extent);
        }
        assert_eq!(runs[0], HISTORY_PAGE, "first bounded page measures rows");
        assert!(
            runs[2] < HISTORY_PAGE / 2,
            "offscreen rows must not execute renderer: {runs:?}"
        );
        assert!(
            (heights[0] - heights[2]).abs() < 1.,
            "virtual rows preserve scroll extent: {heights:?}"
        );
    }

    #[test]
    fn running_native_command_expands_and_renders_updated_tail() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        panel.record_tool_start("first".into(), "read_note".into(), "{}".into());
        panel.record_tool_finish("first".into(), "read_note".into(), "ok".into(), false);
        panel.record_tool_start("native-command".into(), "Codex · Bash".into(), "{}".into());
        panel
            .log
            .lines
            .last_mut()
            .unwrap()
            .trace
            .as_mut()
            .unwrap()
            .result = "working".into();
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| panel.show(ctx),
            )
        };
        fn contains(shape: &egui::Shape, needle: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text().contains(needle),
                egui::Shape::Vec(v) => v.iter().any(|s| contains(s, needle)),
                _ => false,
            }
        }
        let _ = frame(&mut panel, vec![]);
        let out = frame(&mut panel, vec![]);
        fn position(s: &egui::Shape) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text().contains("Codex · Bash") => {
                    Some(t.pos + t.galley.rect.size() * 0.5)
                }
                egui::Shape::Vec(v) => v.iter().find_map(position),
                _ => None,
            }
        }
        assert!(!out
            .shapes
            .iter()
            .any(|s| contains(&s.shape, "实时命令输出")));
        let pos = out
            .shapes
            .iter()
            .find_map(|s| position(&s.shape))
            .expect("running command row");
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let out = frame(&mut panel, vec![]);
        assert!(out
            .shapes
            .iter()
            .any(|s| contains(&s.shape, "实时命令输出")));
        assert!(out.shapes.iter().any(|s| contains(&s.shape, "working")));
        panel
            .log
            .lines
            .last_mut()
            .unwrap()
            .trace
            .as_mut()
            .unwrap()
            .result = format!("{}\nnew output", "🙂".repeat(5000));
        let out = frame(&mut panel, vec![]);
        assert!(
            out.shapes.iter().any(|s| contains(&s.shape, "new output")),
            "live output must render its latest tail"
        );
    }
    #[test]
    fn adjacent_tools_collapse_into_one_accessible_activity_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        panel.record_tool_start("test-a".into(), "read_note".into(), "{}".into());
        panel.record_tool_finish("test-a".into(), "read_note".into(), "ok".into(), false);
        panel.record_tool_start("test-b".into(), "list_tasks".into(), "{}".into());
        panel.record_tool_finish("test-b".into(), "list_tasks".into(), "failed".into(), true);
        for i in 0..3 {
            let id = format!("group-extra-{i}");
            panel.record_tool_start(id.clone(), "read_note".into(), "{}".into());
            panel.record_tool_finish(id, "read_note".into(), "ok".into(), false);
        }
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let frame = |panel: &mut ChatPanel, events: Vec<egui::Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1360., 860.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| panel.show(ctx),
            )
        };
        fn text_position(s: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == needle => {
                    Some(t.pos + t.galley.rect.size() * 0.5)
                }
                egui::Shape::Vec(v) => v.iter().find_map(|s| text_position(s, needle)),
                _ => None,
            }
        }
        frame(&mut panel, vec![]);
        let out = frame(&mut panel, vec![]);
        let find = |out: &egui::FullOutput, needle: &str| {
            out.shapes
                .iter()
                .find_map(|s| text_position(&s.shape, needle))
        };
        let pos = find(&out, "执行了 5 个工具").expect("group summary");
        assert!(
            find(&out, "1 项失败").is_some(),
            "failures must remain visible in collapsed activity"
        );
        assert!(find(&out, "参数").is_none());
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let out = frame(&mut panel, vec![]);
        assert!(find(&out, "已完成").is_some());
        assert!(find(&out, "未完成").is_some());
    }
}
