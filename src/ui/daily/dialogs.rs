//! Only these native dialogs can authorize payments, change macOS
//! registration or remove a saved search. Chat has no corresponding tool.
use super::*;

pub(super) enum Dialog {
    Discard(Option<Box<editor::Editor>>),
    Budget(SearchKey),
    Remove(SearchKey),
    Background,
}

enum Choice {
    Stay,
    Close,
    Profile,
    Discard,
    Apply(Job),
}

impl Desktop {
    pub(in crate::ui) fn daily_dialog(&mut self, ctx: &Context) {
        let Some(dialog) = self.daily.dialog.take() else {
            return;
        };
        let (id, width) = match dialog {
            Dialog::Discard(_) => ("discard-draft", 386.),
            Dialog::Budget(_) => ("daily-reviews", 480.),
            Dialog::Remove(_) => ("remove-daily", 400.),
            Dialog::Background => ("daily-macos", 430.),
        };
        let modal = Modal::new(Id::new(id)).show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 10.;
            let mut choice = Choice::Stay;
            ui.add_enabled_ui(!self.daily.busy, |ui| {
                choice = match dialog {
                    Dialog::Discard(ref next) => discard_prompt(ui, next.is_some()),
                    Dialog::Budget(k) => self.review_budget(ui, k),
                    Dialog::Remove(k) => self.daily.remove_prompt(ui, k),
                    Dialog::Background => self.daily.background_prompt(ui),
                };
            });
            choice
        });
        let close = modal.should_close();
        match modal.inner {
            Choice::Stay if !close => self.daily.dialog = Some(dialog),
            Choice::Discard => {
                if let Dialog::Discard(next) = dialog {
                    self.set_editor(next.map(|e| *e));
                }
            }
            Choice::Stay | Choice::Close => (),
            Choice::Profile => {
                self.hub.access = self.hub.work.current.is_some();
                self.change_tab(Tab::Profile);
            }
            Choice::Apply(req) => self.daily.submit(req),
        }
    }

    fn review_budget(&self, ui: &mut Ui, key: SearchKey) -> Choice {
        let Some(search) = self.daily.inbox.searches.iter().find(|s| s.key == key) else {
            return Choice::Close;
        };
        let profile = self.hub.work.current.as_ref();
        let model = self.hub.model;
        let mut choice = Choice::Stay;
        ui.heading("Scheduled review budget");
        ui.label(RichText::new(&search.plan.name).font(bold(15.)).color(PINE));
        ui.label("Local ranking is free. It uses your profile, feedback and any current classifier scores.");
        if let Some((day, why, usd)) = &search.last_review {
            let cost = usd.map(|v| format!(" · ${v:.6}")).unwrap_or_default();
            ui.label(format!("Last review · {day} · {why}{cost}"));
        }
        if let Some(name) = &search.review_model {
            ui.label(format!("Approved model · {name}"));
            ui.label(
                "This search may send one metered request per local day for up to six jobs. \
                      Disabling reviews stops future requests. A request already sent can finish.",
            );
            if let Some(person) = profile
                && ui.button("Disable scheduled reviews").clicked()
            {
                choice = Choice::Apply(Job::Budget(person.id, key, None));
            }
        } else if !matches!(search.schedule, Schedule::Active { .. }) {
            ui.label("Turn on a daily schedule to allow optional reviews.");
        } else if self.daily.offline || !self.daily.primary {
            ui.label("Open the default index online to enable scheduled reviews.");
        } else if !self.hub.accounts[1] || profile.is_none() {
            ui.label(
                "You need a confirmed profile and an OpenRouter connection for optional reviews.",
            );
            if ui.button("Open Profile").clicked() {
                choice = Choice::Profile;
            }
        } else if let Some(person) = profile {
            let name = format!("Optional · OpenRouter · {}", model.id());
            ui.label(RichText::new(name).font(medium(14.)));
            ui.label("Allow one paid classifier request per local day for this search, covering up to six \
                      new or changed jobs. Manual checks stay local. The cap is on requests. The dollar cost varies.");
            ui.label("Each request sends posting text and the profile evidence below. Free text may identify you. \
                      Pausing or editing this search, changing models or confirming a profile ends this permission.");
            if person.profile.trial {
                ui.colored_label(AMBER, "Your current profile includes trial answers.");
            }
            CollapsingHeader::new("Review the profile data sent").show(ui, |ui| {
                ScrollArea::vertical().max_height(112.).show(ui, |ui| {
                    let evidence = j1r::matching::evidence(&person.profile);
                    ui.monospace(serde_json::to_string_pretty(&evidence).unwrap_or_default());
                });
            });
            if ui.button("Allow 1 paid request per day").clicked() {
                choice = Choice::Apply(Job::Budget(person.id, key, Some(model)));
            }
        }
        if ui.button("Close").clicked() {
            return Choice::Close;
        }
        choice
    }
}

impl Panel {
    fn remove_prompt(&self, ui: &mut Ui, key: SearchKey) -> Choice {
        let Some(search) = self.inbox.searches.iter().find(|s| s.key == key) else {
            return Choice::Close;
        };
        ui.heading("Delete saved search?");
        ui.label(RichText::new(&search.plan.name).font(bold(15.)).color(INK));
        ui.label("This removes the schedule and its shortlist history. You’ll keep your saved jobs and feedback.");
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() {
                return Choice::Close;
            }
            if ui
                .button(RichText::new("Delete search").color(RED))
                .clicked()
            {
                return Choice::Apply(Job::Remove(self.inbox.profile, key));
            }
            Choice::Stay
        })
        .inner
    }

    fn background_prompt(&self, ui: &mut Ui) -> Choice {
        ui.heading("Search while Job Index is closed");
        ui.label("While you’re logged in, macOS can check for due searches, refresh public job boards if \
                  Auto index is on, and put your shortlist in Daily. Missed checks catch up once.");
        ui.label(
            "Ranking stays local unless you separately approve paid reviews for a search. \
                  The background service never contacts employers.",
        );
        match self.background {
            Status::Unavailable => {
                ui.label(if self.offline {
                    "Background access is unavailable in offline mode."
                } else {
                    "Open the installed Mac app with its default index to manage background access. \
                     Otherwise, leave Job Index open or catch up when you reopen it."
                });
            }
            Status::Approval => {
                ui.label(
                    "Allow Job Index under System Settings → General → Login Items & Extensions.",
                );
            }
            _ => (),
        }
        ui.horizontal(|ui| {
            if ui.button("Done").clicked() {
                return Choice::Close;
            }
            match self.background {
                Status::Off | Status::NoRecord
                    if ui.button("Enable background searches").clicked() =>
                {
                    Choice::Apply(Job::Background(true))
                }
                Status::Enabled | Status::Approval
                    if ui.button("Disable background searches").clicked() =>
                {
                    Choice::Apply(Job::Background(false))
                }
                _ => Choice::Stay,
            }
        })
        .inner
    }
}

fn discard_prompt(ui: &mut Ui, replacing: bool) -> Choice {
    ui.label(
        RichText::new(if replacing {
            "Replace your draft?"
        } else {
            "Discard your edits?"
        })
        .font(display(22.))
        .color(INK),
    );
    ui.label("Your unsaved search settings will be lost. Saved searches and chats will stay on this Mac.");
    let mut choice = Choice::Stay;
    ui.horizontal(|ui| {
        if ui.button("Keep editing").clicked() {
            choice = Choice::Close;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let title = if replacing {
                "Replace draft"
            } else {
                "Discard edits"
            };
            if ui
                .add(Button::new(RichText::new(title).color(WHITE)).fill(RED))
                .clicked()
            {
                choice = Choice::Discard;
            }
        });
    });
    choice
}
