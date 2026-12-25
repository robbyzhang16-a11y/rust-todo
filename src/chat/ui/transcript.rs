//! Compact conversation transcript: user messages, assistant Markdown and grouped activity.
use super::{
    chat_column,
    markdown::render_markdown,
    widgets::{
        activity_group, legacy_tool_trace, reference_label, reference_tooltip, task_card,
        tool_details, tool_row, user_message,
    },
};
use crate::chat::{
    history::{ChatLine, TaskCard},
    ChatPanel,
};
use crate::theme::{action_button, heading, quiet_button, BLUE, MUTED, SELECT_ROW, TEXT};
use eframe::egui::{self, Context, Frame, RichText, TextEdit};
use egui_commonmark::CommonMarkCache;

const HISTORY_PAGE: usize = 64;
// Keep exceptionally large model/tool output from generating unbounded egui
// shapes in a single frame. All original text stays in session history.
const MESSAGE_PAGE_BYTES: usize = 24 * 1024;

impl ChatPanel {
    pub(super) fn show_transcript(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        let mut edit_index = None;
        let mut edit_cancel = false;
        let mut edit_submit = false;
        egui::ScrollArea::vertical()
            .id_salt(("chat-history", self.active_id))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .max_height(ui.available_height().max(0.))
            .show(ui, |ui| {
                chat_column(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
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
                    // Fixed-size pages prevent an arbitrarily long chat from
                    // re-rendering its whole history every frame.
                    let history_key = ui.make_persistent_id(("history-page", self.active_id));
                    let total = self.log.lines.len();
                    let max_page = total.saturating_sub(1) / HISTORY_PAGE;
                    let page = ui
                        .data(|d| d.get_temp::<usize>(history_key))
                        .unwrap_or(0)
                        .min(max_page);
                    let end = total.saturating_sub(page.saturating_mul(HISTORY_PAGE));
                    let start = end.saturating_sub(HISTORY_PAGE);
                    if max_page > 0 {
                        ui.horizontal_wrapped(|ui| {
                            if page < max_page && ui.add(quiet_button("显示更早消息")).clicked()
                            {
                                ui.data_mut(|d| d.insert_temp(history_key, page + 1));
                            }
                            if page > 0 && ui.add(quiet_button("较新消息")).clicked() {
                                ui.data_mut(|d| d.insert_temp(history_key, page - 1));
                            }
                            if page > 0 && ui.add(quiet_button("返回最新")).clicked() {
                                ui.data_mut(|d| d.insert_temp(history_key, 0usize));
                            }
                        });
                        ui.add_space(5.);
                    }
                    let mut cards = vec![];
                    let mut index = start;
                    while index < end {
                        let line = &self.log.lines[index];
                        if line.role == "user" {
                            cards.clear();
                            ui.add_space(11.);
                            if let Some(edit) = self.editing.as_mut().filter(|e| e.index == index) {
                                Frame::new()
                                    .fill(SELECT_ROW)
                                    .corner_radius(8)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("编辑消息").size(12.).color(BLUE));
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
                                            edit_cancel = ui.add(quiet_button("取消")).clicked();
                                            edit_submit = ui
                                                .add_enabled(
                                                    !edit.text.trim().is_empty()
                                                        || !line.references.is_empty(),
                                                    action_button("重新生成"),
                                                )
                                                .clicked();
                                        });
                                    });
                            } else if user_message(ui, line, !self.busy() && !self.log_error) {
                                edit_index = Some(index);
                            }
                            index += 1;
                        } else if line.role == "tool" {
                            let group_end = self.log.lines[index..end]
                                .iter()
                                .take_while(|l| l.role == "tool")
                                .count()
                                + index;
                            let group = &self.log.lines[index..group_end];
                            ui.add_space(4.);
                            render_activity(
                                ui,
                                self.active_id,
                                index,
                                group,
                                &mut self.expanded_tools,
                                &mut cards,
                            );
                            index = group_end;
                        } else {
                            ui.add_space(7.);
                            ui.push_id(("chat-md", index), |ui| {
                                render_message(ui, &mut self.md_cache, &line.text, false)
                            });
                            for card in cards.drain(..) {
                                if task_card(ui, &card).clicked() {
                                    self.open_task = Some(card.id);
                                }
                            }
                            index += 1;
                        }
                    }
                    if page == 0 && !self.streaming.is_empty() {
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
    cards: &mut Vec<TaskCard>,
) {
    for line in lines {
        if let Some(card) = line.trace.as_ref().and_then(|t| t.task.as_ref()) {
            cards.push(card.clone());
        }
    }
    let group_key = ui.make_persistent_id(("activity-group", session, first));
    let mut show = true;
    if lines.len() > 1 {
        show = ui.data(|d| d.get_temp::<bool>(group_key)).unwrap_or(false);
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
            let expanded = expanded_tools.contains(&index);
            if tool_row(ui, trace, expanded, true).clicked() {
                if expanded {
                    expanded_tools.remove(&index);
                } else {
                    expanded_tools.insert(index);
                }
            }
            if expanded_tools.contains(&index) {
                tool_details(ui, index, trace);
            }
        } else {
            let legacy = legacy_tool_trace(&line.text);
            tool_row(ui, &legacy, false, false);
        }
    }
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
    fn adjacent_tools_collapse_into_one_accessible_activity_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = ChatPanel::load(dir.path().to_path_buf());
        panel.record_tool_start("test-a".into(), "read_note".into(), "{}".into());
        panel.record_tool_finish("test-a".into(), "read_note".into(), "ok".into(), false);
        panel.record_tool_start("test-b".into(), "list_tasks".into(), "{}".into());
        panel.record_tool_finish("test-b".into(), "list_tasks".into(), "failed".into(), true);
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
        let pos = find(&out, "执行了 2 个工具").expect("group summary");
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
