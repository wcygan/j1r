use super::intelligence::{Command, Hub};
use super::*;
use j1r::profile::{Move, transition};
use j1r::{
    models::{Classifier, Provider},
    profile::{Draft, LEVELS, MAX_CHARS, Profile, SAMPLE, Step, Style as WorkStyle},
};

fn title(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(display(28.)).color(INK));
    hint(ui, subtitle);
    ui.add_space(9.);
}
fn hint(ui: &mut Ui, value: &str) {
    ui.add(Label::new(RichText::new(value).font(normal(14.)).color(MUTED)).wrap());
}
fn heading(ui: &mut Ui, name: &str) {
    ui.label(RichText::new(name).font(bold(15.)).color(INK));
}
fn control(ui: &mut Ui, name: &str, w: f32, primary: bool, icon: Option<Icon>) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(w, 37.), Sense::hover());
    action(ui, r, name, icon, primary).clicked()
}
fn fine(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(medium(12.5)).color(PINE));
}
fn edit(ui: &mut Ui, id: &str, v: &mut String, lines: usize, hint: &str) {
    let mut input = if lines == 1 {
        TextEdit::singleline(v)
    } else {
        TextEdit::multiline(v)
    };
    input = input
        .id_salt(id)
        .font(normal(14.5))
        .hint_text(hint)
        .margin(Margin::same(10))
        .desired_width(ui.available_width())
        .desired_rows(lines)
        .char_limit(if id == "resume" {
            MAX_CHARS + 1
        } else {
            20_000
        });
    ui.add(input);
}
fn card() -> Frame {
    Frame::new()
        .fill(WHITE)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(12)
        .inner_margin(18)
}

impl Desktop {
    pub(super) fn profile_view(&mut self, ui: &mut Ui, r: Rect) {
        let mut cmd = None;
        let mut matches = false;
        let mut recent = false;

        let h = &mut self.hub;
        let current = h.work.current.as_ref();
        let overview = current.is_some() && h.work.draft.is_none();
        let step = h.work.draft.as_ref().map(|d| d.step).unwrap_or_default();
        let busy = h.busy.is_some();
        let previous = h.work.draft.clone();
        let (was_model, was_provider) = (h.model, h.provider);

        let rail = if r.width() < 960. { 208. } else { 254. };
        let side = rect(r.left(), r.top(), rail, r.height());
        ui.painter().rect_filled(side, 0, RAIL);
        vline(ui, side.right(), r.top(), r.bottom());
        let x = side.left() + 20.;
        label(ui, pos2(x, r.top() + 39.), "My profile", display(25.), INK);
        let selected = step as usize;
        if overview {
            label(ui, pos2(x, r.top() + 89.), "Confirmed", bold(15.), PINE);
            if let Some(rev) = current {
                label(
                    ui,
                    pos2(x, r.top() + 115.),
                    format!("v{}   ·   {}", rev.id, date(rev.at)),
                    normal(13.),
                    MUTED,
                );
            }
        } else {
            for (i, name) in ["Résumé", "Review details", "Job preferences", "Confirm"]
                .into_iter()
                .enumerate()
            {
                let y = r.top() + 94. + i as f32 * 43.;
                let active = i == selected && !h.access;
                let color = if active { PINE } else { MUTED };
                if active {
                    ui.painter()
                        .rect_filled(rect(x - 8., y - 19., rail - 24., 38.), 8, SELECTED);
                }
                let center = pos2(x + 12., y);
                ui.painter().circle_filled(
                    center,
                    12.,
                    if active {
                        PINE
                    } else if i < selected {
                        ACCENT
                    } else {
                        LINE
                    },
                );
                if i < selected {
                    icon(ui, center, Icon::Check, 14., PINE);
                } else {
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        i + 1,
                        medium(13.),
                        if active { WHITE } else { BODY },
                    );
                }
                label(ui, pos2(x + 35., y), name, medium(14.), color);
            }
        }
        let sy = r.bottom() - 146.;
        hline(ui, x, sy, side.right() - 20.);
        let account = rect(x, sy + 15., rail - 40., 37.);
        if action(
            ui,
            account,
            if h.access {
                "Back to profile"
            } else {
                "Model access"
            },
            Some(if h.access {
                Icon::ArrowLeft
            } else {
                Icon::Settings
            }),
            false,
        )
        .clicked()
        {
            h.access = !h.access;
            if !busy {
                h.message = None;
            }
        }
        for (i, p) in [Provider::ChatGpt, Provider::OpenRouter]
            .into_iter()
            .enumerate()
        {
            let y = sy + 77. + i as f32 * 27.;
            ui.painter().circle_filled(
                pos2(x + 5., y),
                4.,
                if h.connected(p) { GREEN } else { PALE },
            );
            label(ui, pos2(x + 17., y), p.name(), normal(13.5), BODY);
            right(
                ui,
                pos2(side.right() - 20., y),
                if h.offline {
                    "Offline"
                } else if h.connected(p) {
                    "Linked"
                } else {
                    "Off"
                },
                medium(12.),
                MUTED,
            );
        }
        let remaining = r.width() - rail;
        let w = (remaining - 54.).min(890.);
        let left = side.right() + (remaining - w) / 2.;
        let mut top = r.top() + 27.;
        let bottom = r.bottom() - 73.;
        if let Some(text) = &h.busy {
            label(ui, pos2(left, top + 15.), text, medium(14.), PINE);
            if h.can_stop
                && action(
                    ui,
                    rect(left + w - 115., top, 115., 32.),
                    "Cancel",
                    None,
                    false,
                )
                .clicked()
            {
                h.cancel();
            }
            top += 47.;
        } else if let Some((msg, bad)) = &h.message {
            clipped(
                ui,
                pos2(left, top + 14.),
                w - 112.,
                msg,
                medium(14.),
                if *bad { RED } else { PINE },
            );
            if h.save_error {
                if action(
                    ui,
                    rect(left + w - 96., top, 96., 32.),
                    "Reload",
                    None,
                    false,
                )
                .clicked()
                {
                    cmd = Some(Command::Load);
                }
            } else if tool(ui, rect(left + w - 30., top, 30., 30.), Icon::X, "Dismiss").clicked() {
                h.message = None;
            }
            top += 44.;
        }
        let body = rect(left, top, w + 14., bottom - top);
        let mut main = region(ui, "profile-body", body);
        main.spacing_mut().item_spacing = vec2(8., 8.);
        if busy || h.save_error {
            main.disable();
        }
        let mut foot = region(ui, "profile-footer", rect(left, bottom + 16., w, 41.));
        if busy || h.save_error {
            foot.disable();
        }
        hline(ui, left, bottom, left + w);
        let mut draft = h.work.draft.take().unwrap_or_default();
        let mut editing = !overview;
        ScrollArea::vertical()
            .id_salt(("profile", h.access, overview, selected))
            .auto_shrink([false, false])
            .show(&mut main, |ui| {
                ui.set_width(w);
                if h.access {
                    accounts(ui, h, &mut cmd);
                } else if overview {
                    let rev = h.work.current.as_ref().unwrap();
                    title(
                        ui, "Your matching profile",
                        "Only confirmed details influence your matches. Changes stay in a separate draft until you confirm them."
                    );
                    summary(ui, &rev.profile);
                    ui.add_space(10.);
                    hint(ui, "View matches keeps your search filters. You can also search across all titles and companies from the past week.");
                    if ui.link("Show matches across all recent U.S. jobs").clicked() {
                        matches = true;
                        recent = true;
                    }
                    ui.add_space(10.);
                    if h.delete {
                        ui.colored_label(RED, "Delete every profile revision, chat, job review, saved search, daily shortlist and feedback entry from this index?");
                        ui.horizontal(|ui| {
                            if ui.button("Keep profile").clicked() {
                                h.delete = false;
                            }
                            if ui.button("Delete permanently").clicked() {
                                cmd = Some(Command::Delete);
                            }
                        });
                    } else if ui.link("Delete profile…").clicked() {
                        h.delete = true;
                    }
                } else {
                    match step {
                        Step::Import => import(ui, h, &mut draft, &mut cmd),
                        Step::Review => review(ui, &mut draft),
                        Step::Goals => goals(ui, &mut draft.profile),
                        Step::Confirm => {
                            title(ui, "Ready to match?", "Confirming saves a local revision. You can use it to rank jobs, chat with the agent or request an AI review.");
                            summary(ui, &draft.profile);
                        }
                    }
                }
            });
        let version = h.work.current.as_ref().map(|r| r.id);
        foot.horizontal_centered(|ui| {
            if h.access {
                if control(ui, "Back to profile", 160., true, Some(Icon::ArrowLeft)) {
                    h.access = false;
                }
            } else if overview {
                for (name, step) in [("Edit details", Step::Review), ("New résumé", Step::Import)]
                {
                    if control(ui, name, 121., false, None) {
                        draft = Draft {
                            step,
                            base: version,
                            profile: h.work.current.as_ref().unwrap().profile.clone(),
                            ..Default::default()
                        };
                        draft.profile.trial = false;
                        editing = true;
                        h.accurate = false;
                        h.message = None;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    matches |= control(ui, "View matches", 166., true, Some(Icon::ArrowRight));
                });
            } else {
                if step == Step::Confirm {
                    ui.checkbox(&mut h.accurate, "I confirm these details");
                } else if previous.is_some() {
                    if ui.link("Discard draft").clicked() {
                        h.discard = true;
                    }
                    if w > 620. {
                        hint(
                            ui,
                            if h.saved == h.work.version {
                                "Saved locally"
                            } else {
                                "Saving…"
                            },
                        );
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match step {
                    Step::Import => {
                        let connected = h.connected(h.provider);
                        let ok = !draft.text.trim().is_empty()
                            && draft.text.chars().count() <= MAX_CHARS;
                        if connected && ok {
                            if control(ui, "Send and organize", 190., true, Some(Icon::Sparkles)) {
                                cmd = Some(Command::Normalize(h.provider));
                            }
                        } else if !h.offline
                            && !connected
                            && control(ui, "Connect model", 158., true, None)
                        {
                            h.access = true;
                        }
                        if control(
                            ui,
                            if draft.text.is_empty() {
                                "Enter manually"
                            } else {
                                "Review locally"
                            },
                            136.,
                            h.offline,
                            None,
                        ) {
                            if draft.text.is_empty() {
                                draft.step = transition(step, Move::Next)
                            } else if ok {
                                draft.local_review();
                            } else {
                                h.message =
                                    Some(("Shorten your text to 50,000 characters.".into(), true));
                            }
                        }
                    }
                    Step::Review => {
                        if control(ui, "Set preferences", 163., true, Some(Icon::ArrowRight)) {
                            draft.step = transition(step, Move::Next);
                        }
                        if control(ui, "Back", 74., false, None) {
                            draft.step = transition(step, Move::Back);
                        }
                    }
                    Step::Goals => {
                        if control(ui, "Review profile", 163., true, Some(Icon::ArrowRight)) {
                            match draft.profile.validate() {
                                Ok(()) => {
                                    draft.step = transition(step, Move::Next);
                                    h.accurate = false;
                                }
                                Err(e) => h.message = Some((e.to_string(), true)),
                            }
                        }
                        if control(ui, "Back", 74., false, None) {
                            draft.step = transition(step, Move::Back);
                        }
                    }
                    Step::Confirm => {
                        ui.add_enabled_ui(h.accurate, |ui| {
                            if control(ui, "Confirm profile", 154., true, None) {
                                cmd = Some(Command::Confirm(h.accurate))
                            }
                        });
                        if control(ui, "Back", 74., false, None) {
                            draft.step = transition(step, Move::Back);
                        }
                    }
                });
            }
        });
        if editing && (previous.is_some() || draft != Draft::default()) {
            if draft.step != step {
                h.message = None;
            }
            h.work.draft = Some(draft);
            if h.work.draft != previous {
                h.persist();
            }
        }
        if h.discard {
            let dialog = Modal::new(Id::new("discard-draft")).show(ui.ctx(), |ui| {
                ui.set_width(340.);
                heading(ui,"Discard your draft?");
                hint(ui, "This removes the draft and its imported text. Any confirmed profile stays in place.");
                ui.horizontal(|ui| {
                    if ui.button("Keep editing").clicked() { h.discard = false; }
                    if ui.button("Discard").clicked() { h.discard = false; cmd = Some(Command::Discard); }
                });
            });
            if dialog.should_close() {
                h.discard = false;
            }
        }
        if let Some(c) = cmd {
            h.run(c);
        }
        if h.provider != was_provider {
            self.backend.submit(Request::Preference(
                "normalizer".into(),
                serde_json::to_string(&h.provider).unwrap(),
            ));
        }
        let switched = h.model != was_model;
        if switched {
            self.backend.submit(Request::Preference(
                "classifier".into(),
                serde_json::to_string(&h.model).unwrap(),
            ));
        }
        if matches {
            if recent {
                self.criteria = recent_jobs();
            }
            h.ranked = true;
            h.reviewed_only = false;
            self.criteria.open = true;
            self.change_tab(Tab::Search);
            self.search(false);
        } else if switched && h.ranked {
            self.search(false);
        }
    }
}

fn accounts(ui: &mut Ui, h: &mut Hub, cmd: &mut Option<Command>) {
    title(
        ui,
        "Model access",
        "Connect in your browser. Credentials stay in Job Index’s private folder on this Mac. Connecting does not send your résumé or start a review.",
    );
    if h.offline {
        hint(
            ui,
            "Offline mode is on. Relaunch without --offline to connect.",
        );
    }
    for p in [Provider::ChatGpt, Provider::OpenRouter] {
        let on = h.connected(p);
        let verb = if on { "Disconnect" } else { "Connect" };
        let button = format!("{verb} {}", p.name());
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                heading(ui, p.name());
                if on { fine(ui, "Connected"); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!h.offline, |ui| {
                        if control(ui, &button, 207., !on, None) {
                            *cmd = Some(if on { Command::Disconnect(p) } else { Command::Connect(p) });
                        }
                    });
                });
            });
            let detail = match p {
                Provider::ChatGpt => "Organize your résumé with your ChatGPT account.",
                Provider::OpenRouter => "Review job fit with a decision model. You can also use OpenRouter to organize your résumé. Usage is metered.",
            };
            hint(ui,detail);
        });
    }
    ui.add_space(7.);
    heading(ui, "Résumé normalization");
    ui.horizontal_wrapped(|ui| {
        for p in [Provider::ChatGpt, Provider::OpenRouter] {
            ui.selectable_value(&mut h.provider, p, p.name());
        }
        hint(ui, h.provider.generation_model());
    });
    heading(ui, "Job assessment");
    ui.horizontal_wrapped(|ui| {
        for m in [Classifier::Jev, Classifier::Microsoft] {
            ui.selectable_value(&mut h.model, m, m.id());
        }
    });
    hint(
        ui,
        "Switching models shows that model’s saved reviews. Each new batch needs your approval.",
    );
    if !h.activity.is_empty() {
        ui.separator();
        heading(ui, "Recent activity");
        for call in &h.activity {
            let usage = call.usage;
            let cost = usage
                .usd
                .map(|v| format!("   ·   ${v:.6}"))
                .unwrap_or_default();
            let tokens = usage
                .input
                .map(|n| format!("   ·   {n} in / {} out", usage.output.unwrap_or_default()))
                .unwrap_or_default();
            hint(
                ui,
                &format!(
                    "{}   {}   ·   {}   ·   {}{tokens}{cost}",
                    date(call.at),
                    call.purpose,
                    call.model,
                    call.outcome
                ),
            );
            if matches!(call.outcome.as_str(), "pending" | "unverified") {
                hint(
                    ui,
                    "A previous request may have been billed. Check the provider before proceeding. Interrupted requests are never repeated automatically.",
                );
                if (call.outcome == "unverified" || now() - call.at >= 150_000)
                    && ui.button("Acknowledge interrupted request").clicked()
                {
                    *cmd = Some(Command::Acknowledge);
                }
            }
        }
    }
}

fn import(ui: &mut Ui, h: &mut Hub, d: &mut Draft, cmd: &mut Option<Command>) {
    title(
        ui,
        "Start with your résumé",
        "Drop a PDF or text file here, paste your résumé below, or enter your information by hand.",
    );
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            if control(ui, "Choose file", 144., false, Some(Icon::Upload))
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Résumé", &["pdf", "txt", "md"])
                    .pick_file()
            {
                *cmd = Some(Command::Import(path));
            }
            hint(ui, "PDF or text   ·   Up to 5 MB");
            if d.text.is_empty() {
                if ui.link("Try a sample").clicked() {
                    d.text = SAMPLE.into();
                }
            } else if ui.link("Remove emails, phones and links")
                .on_hover_text("Edits this preview only. Check for names and other personal details before sending.")
                .clicked() {
                d.text = j1r::profile::remove_contact_details(&d.text);
            }
        });
        if ui.is_enabled()
            && let Some(path) = ui.input(|i| i.raw.dropped_files.first()?.path.clone())
        {
            *cmd = Some(Command::Import(path));
        }
        ui.add_space(3.);
        ScrollArea::vertical()
            .id_salt("text-preview")
            .max_height(241.)
            .show(ui, |ui| {
                edit(ui, "resume", &mut d.text, 9, "Paste résumé text here…");
            });
        ui.horizontal_wrapped(|ui| {
            fine(
                ui,
                &format!("{} / 50,000 characters", amount(d.text.chars().count())),
            );
            hint(
                ui,
                "Drafts are stored locally. The file itself is never uploaded.",
            );
        });
    });
    ui.add_space(5.);
    if !h.offline {
        heading(ui, "How should we organize it?");
        if !h.connected(h.provider)
            && let Some(p) = [Provider::ChatGpt, Provider::OpenRouter]
                .into_iter()
                .find(|p| h.connected(*p))
            && ui.link(format!("Use {} instead", p.name())).clicked()
        {
            h.provider = p;
        }
        let p = h.provider;
        let metered = if p == Provider::OpenRouter {
            " OpenRouter charges for this request."
        } else {
            ""
        };
        hint(
            ui,
            &format!(
                "“Send and organize” sends this text with line numbers to {} ({}) once. Remove any private details first.{metered}",
                p.name(),
                p.generation_model()
            ),
        );
    }
    hint(
        ui,
        "Local review sorts common section headings on your Mac. You can edit every field before you confirm.",
    );
}

fn review(ui: &mut Ui, d: &mut Draft) {
    title(
        ui,
        "Check your details",
        "Edit anything missing or incorrect. Keep your contact details out of the matching fields.",
    );
    if d.dropped > 0 {
        ui.colored_label(
            AMBER,
            format!(
                "{} unsupported suggestions were left out. Check the original text.",
                d.dropped
            ),
        );
    }
    if !d.text.is_empty() {
        ui.collapsing("Compare with original text", |ui| {
            ScrollArea::vertical().max_height(172.).show(ui, |ui| {
                ui.add(
                    Label::new(RichText::new(&d.text).font(normal(14.)).color(BODY))
                        .wrap()
                        .selectable(true),
                );
            });
        });
    }
    strengths(ui, &d.profile);
    let f = &mut d.profile.facts;
    let old = d.extracted.as_ref();
    for (label, v, original, n, placeholder) in [
        (
            "Name",
            &mut f.name,
            old.map(|f| &f.name),
            1,
            "Optional, stays on this device",
        ),
        (
            "Summary",
            &mut f.summary,
            old.map(|f| &f.summary),
            2,
            "What kind of work have you done?",
        ),
        (
            "Skills",
            &mut f.skills,
            old.map(|f| &f.skills),
            2,
            "Comma-separated tools and skills",
        ),
        (
            "Experience",
            &mut f.experience,
            old.map(|f| &f.experience),
            4,
            "Roles, companies, dates and results",
        ),
        (
            "Projects",
            &mut f.projects,
            old.map(|f| &f.projects),
            2,
            "Relevant projects and accomplishments",
        ),
        (
            "Education",
            &mut f.education,
            old.map(|f| &f.education),
            2,
            "Degrees, certifications or training",
        ),
    ] {
        ui.horizontal(|ui| {
            heading(ui, label);
            if let Some(o) = original
                && o != v
            {
                fine(ui, "Edited");
            }
        });
        edit(ui, label, v, n, placeholder);
    }
}

fn goals(ui: &mut Ui, p: &mut Profile) {
    title(
        ui,
        "What are you looking for?",
        "We always search U.S. jobs. These preferences guide ranking within your search filters. Leave optional fields open if you’re unsure.",
    );
    let g = &mut p.goals;
    heading(ui, "Target titles");
    edit(
        ui,
        "roles",
        &mut g.roles,
        1,
        "Backend Engineer, Platform Engineer",
    );
    ui.collapsing("Choose from common titles", |ui| {
        ui.horizontal_wrapped(|ui| {
            for role in j1r::roles::ROLES {
                let mut parts = g
                    .roles
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                let pos = parts.iter().position(|s| s.eq_ignore_ascii_case(role));
                if ui.selectable_label(pos.is_some(), role).clicked() {
                    if let Some(i) = pos {
                        parts.remove(i);
                    } else {
                        parts.push(role);
                    }
                    g.roles = parts.join(", ");
                }
            }
        });
    });
    heading(ui, "Target level");
    ui.horizontal_wrapped(|ui| {
        for (i, l) in LEVELS.iter().enumerate() {
            ui.selectable_value(&mut g.level, i, *l);
        }
    });
    heading(ui, "Work arrangement");
    ui.horizontal_wrapped(|ui| {
        for s in [
            WorkStyle::Any,
            WorkStyle::Remote,
            WorkStyle::HybridOrRemote,
            WorkStyle::Onsite,
        ] {
            ui.selectable_value(&mut g.style, s, s.label());
        }
    });
    ui.columns(2, |cols| {
        heading(&mut cols[0], "Preferred locations");
        heading(&mut cols[1], "Minimum annual pay (USD)");
        edit(&mut cols[0], "places", &mut g.places, 1, "Chicago, Seattle");
        edit(&mut cols[1], "pay", &mut g.min_salary, 1, "No minimum");
    });
    heading(ui, "Will you need visa sponsorship?");
    ui.horizontal(|ui| {
        for (v, l) in [
            (None, "Leave open"),
            (Some(true), "Yes"),
            (Some(false), "No"),
        ] {
            ui.selectable_value(&mut g.sponsorship, v, l);
        }
    });
    hint(
        ui,
        "Pay and sponsorship stay local. Unknown requirements are flagged for review.",
    );
}

fn strengths(ui: &mut Ui, p: &Profile) {
    use j1r::retrieval::{Source, signals};
    let evidence = signals(p);
    let shown = evidence
        .iter()
        .filter(|t| t.source == Source::Experience)
        .take(8)
        .map(|s| s.label.as_str())
        .collect::<Vec<_>>();
    if !shown.is_empty() {
        heading(ui, "Evidence from work");
        fine(ui, &shown.join("   ·   "));
        ui.collapsing("See the supporting lines", |ui| {
            for signal in evidence.iter().filter(|t| t.source == Source::Experience) {
                let line = p
                    .facts
                    .experience
                    .lines()
                    .nth(signal.line - 1)
                    .unwrap_or("");
                fine(ui, &signal.label);
                hint(ui, line);
            }
        });
    }
}

fn summary(ui: &mut Ui, p: &Profile) {
    if p.trial {
        ui.colored_label(
            AMBER,
            "Test profile   ·   Edit details and confirm your preferences to finalize it.",
        );
    }
    let g = &p.goals;
    let f = &p.facts;
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        fine(ui, "LOOKING FOR");
        heading(ui, &g.roles);
        hint(
            ui,
            &format!(
                "United States   ·   {}   ·   {}",
                LEVELS[g.level],
                g.style.label()
            ),
        );
        if !g.places.trim().is_empty() {
            hint(ui, &g.places);
        }
        let pay = g
            .floor()
            .map(|v| format!("At least ${} / year", amount(v as usize)))
            .unwrap_or("No salary minimum".into());
        let visa = match g.sponsorship {
            Some(true) => "Needs sponsorship",
            Some(false) => "No sponsorship needed",
            None => "Sponsorship left open",
        };
        hint(ui, &format!("{pay}   ·   {visa}"));
    });
    strengths(ui, p);
    for (name, field) in [
        ("Name", &f.name),
        ("Summary", &f.summary),
        ("Skills", &f.skills),
        ("Experience", &f.experience),
        ("Projects", &f.projects),
        ("Education", &f.education),
    ] {
        if !field.trim().is_empty() {
            heading(ui, name);
            ui.add(
                Label::new(RichText::new(field).font(normal(14.5)).color(BODY))
                    .wrap()
                    .selectable(true),
            );
        }
    }
}
