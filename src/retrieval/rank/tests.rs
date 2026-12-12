use super::*;

fn profile() -> Profile {
    let mut p = Profile::default();
    p.goals.roles = "Backend Software Engineer".into();
    p.goals.level = 4;
    p.facts.experience = "Designed settlement services in Java, Rust and PostgreSQL.".into();
    p.facts.skills = "Java, Rust, Go, PostgreSQL, Kubernetes, Kafka".into();
    p
}
fn doc(description: &str) -> Document<'_> {
    Document {
        title: "Senior Software Engineer",
        role: Some("Software Engineer"),
        style: "unknown",
        description,
    }
}

#[test]
fn work_beats_optional_repetition_and_incidental_mentions() {
    let r = Ranker::new(&profile());
    let direct = r.rank(&doc(
        "Minimum qualifications\nBuild the backend in Rust using PostgreSQL.",
    ));
    let incidental = r.rank(&doc(
        "Collaborate with backend engineers on the app.\nNice to have\nRust and PostgreSQL.",
    ));
    assert!(direct.work > incidental.work);
    assert!(direct.evidence > incidental.evidence);
    assert_eq!(
        direct.excerpt.as_deref(),
        Some("Build the backend in Rust using PostgreSQL.")
    );
    assert!(incidental.excerpt.is_none());
    let repeat = r.rank(&doc(&format!(
        "Minimum qualifications\n{}",
        "Build the backend in Rust using PostgreSQL.\n".repeat(30)
    )));
    assert_eq!(repeat.points(), direct.points());
    assert_eq!(repeat.overlap, direct.overlap);
    let noise = r.rank(&doc(
        "Benefits\nRust, Java, PostgreSQL, Go and Kafka\nEqual opportunity employer",
    ));
    assert!(noise.overlap.is_empty());
    assert_eq!(noise.evidence, 0.);
    let restart = r.rank(&doc("Benefits\nJava\nRequirements\nRust"));
    assert_eq!(restart.overlap, ["Rust"]);
}

#[test]
fn title_intent_is_not_a_resume_claim_and_contact_fields_never_score() {
    let mut p = profile();
    p.facts.experience = "Wrote JavaScript.".into();
    p.facts.skills.clear();
    p.facts.name = "Rust Go".into();
    p.facts.education = "Kubernetes College".into();
    let doc = doc("Build Rust backend services with Java, Go and Kubernetes.");
    let a = Ranker::new(&p).rank(&doc);
    assert!(a.work > 0.5 && a.overlap.is_empty());
    p.facts.name = "Another Name".into();
    p.facts.education.clear();
    assert_eq!(a.points(), Ranker::new(&p).rank(&doc).points());
    p.facts.experience.push_str(" Operated Rust services.");
    assert_eq!(Ranker::new(&p).rank(&doc).overlap, ["Rust"]);
}

#[test]
fn evidence_strength_and_aliases_are_local_and_bounded() {
    let mut p = profile();
    let r = Ranker::new(&p);
    let d = doc("Rust Postgres K8s Golang");
    let w = r.rank(&d);
    for label in ["Rust", "PostgreSQL", "Kubernetes", "Go"] {
        assert!(w.overlap.iter().any(|s| s == label), "{:?}", w.overlap);
    }
    assert!(
        r.rank(&doc("JavaScript developers go to market with MongoDB."))
            .overlap
            .is_empty()
    );
    assert!(
        r.rank(&doc("No experience with Rust is required."))
            .overlap
            .is_empty()
    );
    p.facts.experience.clear();
    assert!(w.points() > Ranker::new(&p).rank(&d).points());
    assert!(w.points().is_finite());
}

#[test]
fn specificity_is_per_pool_order_independent_and_counts_one_alias_once() {
    let p = profile();
    let evidence = |profile: &Profile, text: &str| {
        let r = Ranker::new(profile);
        let mut fits = [
            r.rank(&doc(text)),
            r.rank(&doc("Java")),
            r.rank(&doc("Java")),
        ];
        compare(&mut fits);
        fits
    };
    let mut a = evidence(&p, "Kubernetes and Java.");
    assert!(a[0].distinctive > 0.);
    assert_eq!(a[1].distinctive, 0.);
    let original = a[0].points();
    let mut aliases = p;
    aliases
        .facts
        .skills
        .push_str(", K8s, Postgres, Golang, Java");
    let other = evidence(&aliases, "Kubernetes K8s Kubernetes K8s and Java.");
    assert_eq!(a[0].evidence, other[0].evidence);
    assert_eq!(original, other[0].points());
    a.reverse();
    compare(&mut a);
    assert_eq!(original, a[2].points());
    compare(&mut a[2..]);
    assert_eq!(a[2].distinctive, 0.);
    compare(&mut a);
    assert_eq!(original, a[2].points());
    compare(&mut a[0..0]);
}

#[test]
fn incidental_text_cannot_claim_specialty_or_take_the_rare_term_bonus() {
    let mut p = profile();
    p.facts.skills.clear();
    p.facts.experience = "Worked on data tools. https://example.org/rust/kafka".into();
    p.facts.summary = "kubernetes@example.com".into();
    let r = Ranker::new(&p);
    let mut fits = [
        r.rank(&doc("Use Rust, Kafka and Kubernetes.")),
        r.rank(&doc("Reports.")),
    ];
    compare(&mut fits);
    assert_eq!(fits[0].distinctive, 0.);
    assert!(fits[0].overlap.is_empty());
    let r = Ranker::new(&profile());
    let mut fits = [
        r.rank(&doc("Nice to have\nRust and Kafka.")),
        r.rank(&doc("Reports.")),
    ];
    compare(&mut fits);
    assert_eq!(fits[0].distinctive, 0.);
    assert!(fits[0].excerpt.is_none());
    assert!(fits[0].evidence > 0.);
}

#[test]
fn location_preferences_match_all_known_us_sites_but_no_overseas_branch() {
    let mut p = profile();
    p.goals.places = "Seattle, London".into();
    let r = Ranker::new(&p);
    let d = doc("Design APIs");
    assert!(
        r.rank_with(&d, &["Chicago, IL".into(), "Seattle, WA".into()], &[])
            .place
    );
    assert!(
        !r.rank_with(&d, &["Chicago, IL".into(), "London, UK".into()], &[])
            .place
    );
    assert!(!r.rank_with(&d, &[], &[]).place);
}

#[test]
fn missing_arrangement_salary_and_visa_are_neutral() {
    let mut p = profile();
    p.goals.style = Style::Remote;
    p.goals.sponsorship = Some(true);
    p.goals.min_salary = "180000".into();
    p.goals.places = "Chicago, Seattle".into();
    let r = Ranker::new(&p);
    let d = doc("Build a backend in Rust.");
    let plain = r.rank(&d);
    assert!(plain.caution().is_none());
    for range in [
        "USD from 100000 / year",
        "USD 100 – 130 / hour",
        "CAD 80000 – 90000 / year",
    ] {
        let w = r.rank_with(&d, &[], &[range.to_string()]);
        assert_eq!(plain.points(), w.points());
    }
    let low = "USD 110,000 – 135,000 / year".to_owned();
    let high = "USD 155,000 – 210,000 / year".to_owned();
    assert!(
        r.rank_with(&d, &[], std::slice::from_ref(&low))
            .pay_conflict
    );
    assert!(!r.rank_with(&d, &[], &[low, high]).pay_conflict);
    assert!(r.rank_with(&d, &["Chicago, IL".into()], &[]).points() > plain.points());
    assert_eq!(
        r.rank_with(&d, &["Portland, OR".into()], &[]).points(),
        plain.points()
    );
    let restricted = doc("We cannot sponsor a work visa for this position.");
    assert!(r.rank(&restricted).sponsorship_check);
    assert!(
        !r.rank(&doc("We cannot sponsor local events."))
            .sponsorship_check
    );
    p.goals.sponsorship = None;
    assert!(!Ranker::new(&p).rank(&restricted).sponsorship_check);
    let onsite = Document {
        style: "onsite",
        ..d
    };
    assert!(r.rank(&onsite).style_conflict);
}

#[test]
fn topics_use_whole_words_and_section_context() {
    let r = Ranker::with_preferences(
        &profile(),
        &[" performance ", " payments ", " backend ", " rust "],
    );
    let w = r.rank(&doc(
        "High-performance culture. Your package includes sign-on payments.",
    ));
    assert_eq!(w.preferences, [0.; 4]);
    let m = r.rank(&doc(
        "Build back-end services in Rust for payments. Improve performance.",
    ));
    assert!(m.preferences.iter().all(|&x| x >= 0.7));
    assert!(m.overlap.iter().any(|x| x == "Rust"));
    assert!(m.excerpt.is_some());
}

#[test]
fn level_is_soft_and_alternative_minima_are_not_conflicts() {
    let mut p = profile();
    p.facts.summary = "5 years building software.".into();
    let r = Ranker::new(&p);
    let exact_title = r.rank(&doc("Assist with general onboarding."));
    let evidence = r.rank(&Document {
        title: "Software Engineer",
        ..doc("Build backend systems in Rust.")
    });
    assert!(evidence.points() > exact_title.points());
    assert_eq!(
        r.rank(&doc("10 years of software engineering.")).shortfall,
        5
    );
    assert_eq!(
        r.rank(&doc(
            "10 years of software engineering or a degree and 5 years in software development"
        ))
        .shortfall,
        0
    );
    assert_eq!(
        r.rank(&doc("Nice to have\n10 years of software engineering."))
            .shortfall,
        0
    );
    assert!(!r.rank(&doc("")).described);
}

#[test]
fn specialization_comes_from_work_and_projects_not_identity_or_contact_text() {
    let mut p = Profile::default();
    p.goals.roles = "Software Engineer".into();
    p.facts.name = "Cloud Evaluation".into();
    p.facts.education = "University of Robotics".into();
    p.facts.experience = "Owned reconciliation at Brightlamp.\ncloud@brightlamp.example".into();
    p.facts.projects = "Rotated client credentials.".into();
    let r = Ranker::new(&p);
    let quote = "You will improve reconciliation for our clearing team.";
    let mut fits = [
        r.rank(&doc(quote)),
        r.rank(&doc("Manage credential rotation.")),
        r.rank(&doc("Cloud evaluation and robotics at Brightlamp.")),
        r.rank(&doc("Benefits\nReconciliation and credentials.")),
        r.rank(&doc("We operate internationally.")),
    ];
    compare(&mut fits);
    assert_eq!(fits[0].excerpt.as_deref(), Some(quote));
    assert!(fits[0].points() > fits[4].points());
    assert!(fits[1].distinctive > 0.);
    assert_eq!(fits[2].distinctive, 0.);
    assert_eq!(fits[3].distinctive, 0.);
    assert_eq!(fits[2].excerpt, None);
    assert!(fits[0].clone().into_fit().score.is_none());
}

#[test]
fn task_spellings_are_unique_and_evidence_counts_once() {
    let mut seen = std::collections::HashSet::new();
    for word in include_str!("tasks.txt").split_ascii_whitespace() {
        assert!(word.bytes().all(|x| x.is_ascii_lowercase()));
        assert!(seen.insert(word), "duplicate task alias {word}");
    }
    let mut p = Profile::default();
    p.facts.skills = "credentials, credential".into();
    let terms = distinct::vocabulary(&p, &[(Source::Experience, words("credentials"))]);
    assert_eq!(terms.len(), 1);
    assert!(!terms[0].from_work);
    assert!(terms[0].aliases.iter().any(|k| k == " credential "));
}

#[test]
fn backend_duties_need_work_or_experience_in_a_relevant_section() {
    for yes in [
        "Experience developing and maintaining back-end software.",
        "Build, test and operate secure microservices.",
        "About us\nOur company builds products.\n## What you'll do\nOwn our backend.",
        "You’ll work on the backend for our payments product.",
        "Our primary focus is on the back-end.",
        "As a senior backend engineer, you advise infrastructure teams.",
        "As a Sr. Staff Backend Engineer, you advise infrastructure teams.",
        "Work across the stack, from backend services to the user interface.",
        "As a backend engineer, you'll be responsible for API design.",
        "5 years of experience with backend systems.",
        "Design reliable distributed systems.\nRequirements\nDepth in backend systems programming.",
        "Microservices, queues and transactions required. Own production APIs.",
        "Qualifications\n5 years of server-side development experience.",
        "Work with client teams. Design backend features in Rust.",
    ] {
        assert!(backend_duties(yes), "{yes}");
    }
    for no in [
        "Build dashboards and collaborate with backend engineers.",
        "Create a UI that consumes backend services.",
        "Experience designing automation for APIs, UI and distributed microservices.",
        "Nice to have\nExperience developing microservices.",
        "About us\nWe build server-side tools.\nYour impact\nWrite documentation.",
        "Build a client. Our backend team supports it.",
        "Backend development experience is not required.",
        "You collaborate with a senior backend engineer.",
        "As a UI engineer you work with a senior backend engineer.",
        "You will not work on the backend.",
        "Familiarity with large-scale backend systems.",
        "Work on frontend features. Knowledge of large-scale distributed systems and backend components.",
        "Own APIs. Collaborate with backend engineers on releases.",
        "Develop distributed systems.\nDesirable experience\nServer side development.",
        "Own a UI to consume APIs. Familiarity with microservices.",
        "No backend experience necessary.",
    ] {
        assert!(!backend_duties(no), "{no}");
    }
}
