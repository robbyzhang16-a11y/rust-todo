//! Native composer keyboard navigation, IME handling, and send behavior.
use crate::theme::TEXT;
use eframe::egui::{self, TextEdit};

/// Intercept an unmodified Up/Down only at the corresponding visual edge.
#[cfg(test)]
pub(super) fn recall_input(
    ui: &mut egui::Ui,
    text: &mut String,
    recall: &mut crate::chat::composer::Recall,
    messages: &[String],
    composing: bool,
) {
    recall_input_with_id(
        ui,
        text,
        recall,
        messages,
        composing,
        egui::Id::new("ai-chat-message"),
    );
}
pub(super) fn recall_input_with_id(
    ui: &mut egui::Ui,
    text: &mut String,
    recall: &mut crate::chat::composer::Recall,
    messages: &[String],
    composing: bool,
    id: egui::Id,
) {
    if composing || !ui.memory(|m| m.has_focus(id)) {
        return;
    }
    let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) else {
        return;
    };
    let width = (ui.available_width() - 2.).max(1.);
    let galley = ui.painter().layout(
        text.clone(),
        egui::TextStyle::Body.resolve(ui.style()),
        TEXT,
        width,
    );
    let Some(range) = state.cursor.range(&galley) else {
        return;
    };
    if !range.is_empty() {
        return;
    }
    let row = range.primary.rcursor.row;
    // Do not intercept IME, another modifier, or text changes in the same frame.
    let key = ui.input(|i| {
        if i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Ime(_) | egui::Event::Text(_) | egui::Event::Paste(_)
            )
        }) {
            return None;
        }
        i.events.iter().find_map(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if *modifiers == egui::Modifiers::NONE
                && ((*key == egui::Key::ArrowUp && row == 0)
                    || (*key == egui::Key::ArrowDown && row + 1 == galley.rows.len())) =>
            {
                Some(*key)
            }
            _ => None,
        })
    });
    if let Some(key) = key {
        if recall.navigate(text, messages, key == egui::Key::ArrowUp) {
            ui.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, key);
            });
            // Up can continue into older turns from the first visual row;
            // Down can advance immediately for ordinary single-line messages.
            let index = if key == egui::Key::ArrowUp {
                0
            } else {
                text.chars().count()
            };
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index),
                )));
            state.store(ui.ctx(), id);
        }
    }
}
#[cfg(test)]
pub(in crate::chat) fn chat_input(
    ui: &mut egui::Ui,
    text: &mut String,
    enabled: bool,
    ime: &mut bool,
    focus: &mut bool,
    has_reference: bool,
) -> bool {
    chat_input_with_id(
        ui,
        text,
        enabled,
        ime,
        focus,
        has_reference,
        egui::Id::new("ai-chat-message"),
    )
}
pub(super) fn chat_input_with_id(
    ui: &mut egui::Ui,
    text: &mut String,
    enabled: bool,
    ime: &mut bool,
    focus: &mut bool,
    has_reference: bool,
    id: egui::Id,
) -> bool {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut composing = *ime;
    let mut ime_event = false;
    let enter=ui.input(|i|{
        for ev in &i.events{
            if focused{if let egui::Event::Ime(event)=ev{
                ime_event=true;
                match event{egui::ImeEvent::Enabled=>composing=true,egui::ImeEvent::Preedit(s)=>composing=!s.is_empty(),egui::ImeEvent::Commit(_)|egui::ImeEvent::Disabled=>composing=false}
            }}
        }
        i.events.iter().any(|ev|matches!(ev,egui::Event::Key{key:egui::Key::Enter,pressed:true,repeat:false,modifiers,..} if !modifiers.shift&&!modifiers.alt))
    });
    if !focused {
        composing = false;
    }
    *ime = composing;
    let input = ui.add_enabled(
        enabled,
        TextEdit::multiline(text)
            .id(id)
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::SHIFT,
                egui::Key::Enter,
            ))
            .desired_width(f32::INFINITY)
            .desired_rows(2)
            .frame(false)
            .margin(egui::Margin::symmetric(1, 3))
            .hint_text("向 AI 提问…（Enter 发送，Shift+Enter 换行）"),
    );
    if enabled && *focus {
        input.request_focus();
        *focus = false;
    }
    enabled
        && input.has_focus()
        && enter
        && !composing
        && !ime_event
        && (!text.trim().is_empty() || has_reference)
}
#[cfg(test)]
mod recall_tests {
    use super::*;
    use crate::chat::composer::Recall;
    use egui::{Rect, Vec2};

    #[test]
    fn arrows_move_inside_multiline_and_recall_at_edges() {
        let ctx = egui::Context::default();
        let id = egui::Id::new("ai-chat-message");
        let mut text = "one\ntwo\nthree".to_owned();
        let mut recall = Recall::default();
        let messages = vec!["old".to_owned(), "latest".to_owned()];
        let mut focus = true;
        let mut ime = false;
        let frame = |events,
                     text: &mut String,
                     recall: &mut Recall,
                     ime: &mut bool,
                     focus: &mut bool| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(420., 300.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        recall_input(ui, text, recall, &messages, *ime);
                        assert!(!chat_input(ui, text, true, ime, focus, false));
                    });
                },
            );
        };
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let set_cursor = |index| {
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index),
                )));
            state.store(&ctx, id);
        };
        frame(vec![], &mut text, &mut recall, &mut ime, &mut focus);
        set_cursor(5); // second line
        frame(
            vec![key(egui::Key::ArrowUp, true)],
            &mut text,
            &mut recall,
            &mut ime,
            &mut focus,
        );
        assert_eq!(text, "one\ntwo\nthree");
        frame(
            vec![key(egui::Key::ArrowUp, false)],
            &mut text,
            &mut recall,
            &mut ime,
            &mut focus,
        );
        set_cursor(0);
        frame(
            vec![key(egui::Key::ArrowUp, true)],
            &mut text,
            &mut recall,
            &mut ime,
            &mut focus,
        );
        assert_eq!(text, "latest");
        frame(
            vec![key(egui::Key::ArrowUp, false)],
            &mut text,
            &mut recall,
            &mut ime,
            &mut focus,
        );
        frame(
            vec![key(egui::Key::ArrowDown, true)],
            &mut text,
            &mut recall,
            &mut ime,
            &mut focus,
        );
        assert_eq!(text, "one\ntwo\nthree");
    }
}
