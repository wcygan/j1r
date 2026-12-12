//! The editor owns its keystrokes and can only request a send.
use super::*;

impl Panel {
    pub(super) fn composer(
        &mut self,
        ui: &mut Ui,
        b: Rect,
        idle: bool,
        connected: bool,
        offline: bool,
        days: u32,
    ) -> Option<Intent> {
        let mut intent = None;
        let top = b.top() + 16.;
        let wide = b.width() >= 355.;
        let mut use_filters = !self.ignore_filters;
        let filters = rect(
            b.left() - 4.,
            top - 14.,
            if wide { 141. } else { 108. },
            28.,
        );
        if check(ui, filters, if wide { "Use Jobs filters" } else { "Use filters" }, &mut use_filters)
            .on_hover_text("Include filters from Jobs in your next message. Edits in Search settings only update the local shortlist.")
            .clicked()
        {
            self.ignore_filters = !use_filters;
        }
        let conditions = if self.ignore_filters {
            "US jobs  ·  7 days by default".to_owned()
        } else {
            format!(
                "US jobs  ·  {days} {}",
                if days == 1 { "day" } else { "days" }
            )
        };
        let x = filters.right() + 10.;
        clipped(
            ui,
            pos2(x, top),
            b.right() - x - 30.,
            &conditions,
            normal(13.),
            MUTED,
        );
        if tool(
            ui,
            rect(b.right() - 27., top - 13., 27., 27.),
            Icon::Info,
            "What the agent can see",
        )
        .clicked()
        {
            self.page = Screen::Context;
        }
        let box_rect = rect(b.left(), b.top() + 35., b.width(), 94.);
        let focused = self.typing(ui.ctx());
        ui.painter().rect_filled(box_rect, 12, RAIL);
        border(ui, box_rect, 12, if focused { PINE } else { LINE });
        let running = self.sending.is_some();
        let ready = idle && self.loaded && connected && !offline && !running;
        let enter = focused
            && ready
            && ui.input_mut(|i| {
                // consume_key ignores extra Shift and Alt. Never turn a
                // newline or a held key into an authorized message.
                let mut submit = false;
                i.events.retain(|event| {
                    if let Event::Key {
                        key: Key::Enter,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } = event
                        && (modifiers.matches_exact(Modifiers::NONE)
                            || modifiers.matches_exact(Modifiers::COMMAND))
                    {
                        submit |= !*repeat;
                        return false;
                    }
                    true
                });
                submit
            });
        let editbox = rect(
            box_rect.left() + 14.,
            box_rect.top() + 10.,
            box_rect.width() - 28.,
            44.,
        );
        let mut input = region(ui, "agent-input", editbox);
        ScrollArea::vertical()
            .max_height(44.)
            .id_salt("compose")
            .show(&mut input, |ui| {
                let response = ui.add(
                    TextEdit::multiline(&mut self.draft)
                        .id(editor())
                        .font(normal(15.))
                        .hint_text(RichText::new("Ask about jobs…").color(MUTED))
                        .char_limit(MAX_MESSAGE)
                        .frame(false)
                        .desired_rows(2)
                        .desired_width(ui.available_width())
                        .return_key(Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))),
                );
                if self.loaded && std::mem::take(&mut self.focus) {
                    response.request_focus();
                }
            });
        let base = box_rect.bottom() - 23.;
        let disabled = self.history.current.is_some() || !idle;
        let mut route = region(
            ui,
            "chat-route",
            rect(b.left() + 14., base - 13., 170., 28.),
        );
        if disabled {
            label(
                &route,
                pos2(b.left() + 16., base),
                self.provider.name(),
                medium(13.),
                MUTED,
            );
        } else {
            ComboBox::from_id_salt("chat-provider")
                .width(136.)
                .selected_text(self.provider.name())
                .show_ui(&mut route, |ui| {
                    ui.selectable_value(&mut self.provider, Provider::ChatGpt, "ChatGPT");
                    ui.selectable_value(
                        &mut self.provider,
                        Provider::OpenRouter,
                        "OpenRouter · paid",
                    );
                });
        }
        if running {
            let stop = rect(b.right() - 90., base - 16., 82., 32.);
            if action(ui, stop, "Stop", Some(Icon::Square), false)
                .on_hover_text("Stop after this request")
                .clicked()
            {
                intent = Some(Intent::Stop);
            }
        } else if !connected && !offline {
            let open = rect(b.right() - 105., base - 16., 97., 32.);
            if action(ui, open, "Connect", None, true).clicked() {
                intent = Some(Intent::Access);
            }
        } else {
            let send = rect(b.right() - 43., base - 16., 34., 32.);
            let ok = ready && !self.draft.trim().is_empty();
            let mut buttons = region(ui, "agent-send", send);
            if !ok {
                buttons.disable();
            }
            let response = button(&mut buttons, send, "send", "Send message");
            ui.painter()
                .rect_filled(send, 9, if ok { PINE } else { LINE });
            icon(
                ui,
                send.center(),
                Icon::ArrowUp,
                19.,
                if ok { WHITE } else { MUTED },
            );
            if ok && (enter || response.clicked()) {
                intent = Some(Intent::Ask);
            }
            response.on_hover_text("Send message   ↵");
        }
        let text = if offline {
            "Offline  ·  Saved chats only"
        } else if self.provider == Provider::OpenRouter {
            "Metered  ·  Confirm before sending"
        } else if running {
            "You can keep browsing while I search."
        } else {
            "Up to 6 requests  ·  Shift + Return for a new line"
        };
        clipped(
            ui,
            pos2(b.left() + 2., b.bottom() - 18.),
            b.width() - 4.,
            text,
            normal(12.),
            MUTED,
        );
        intent
    }
}
