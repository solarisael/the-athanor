use hearth_ids::{CommonsOrRoomKey, NonEmptyText, RoomKey, UnitFraction};
use presence::{anamnesis::*, lessons::*, recall::*, routing::*, *};
use protocol::RecallHit;
use std::num::NonZeroU32;

type Check = Result<(), Box<dyn std::error::Error>>;

#[test]
fn supplied_evidence_alone_determines_each_rooms_viewport() -> Check {
    let room = RoomKey::parse("study")?;
    let other = RoomKey::parse("garden")?;
    let hits: Vec<_> = (0..=MAX_CANDIDATES)
        .map(|i| RecallHit {
            amendments: vec!["海\nbeacon".into()],
            neighbors: Vec::new(),
            id: format!("source-{i}"),
            title: "Beacon".into(),
            excerpt: "海é𝔽".repeat(100),
            score: 2.0,
        })
        .collect();
    let frame = PresenceFrame::room(&room);
    let plan = RecallProfile::default().plan("lighthouse");
    let whole = prepare(&room, plan.query, &hits, &[], usize::MAX);
    assert!(whole.contains("study"));
    assert!(whole.contains("海é𝔽"));
    assert!(whole.contains("Correction: 海 beacon"));
    assert!(whole.contains(&format!("source-{}", MAX_CANDIDATES - 1)));
    assert!(!whole.contains(&format!("source-{MAX_CANDIDATES}")));
    assert!(!prepare(&other, "Okay, thanks!", &hits, &[], 1024).contains("Beacon"));
    assert_eq!(whole, prepare(&room, plan.query, &hits, &[], usize::MAX));
    let past = [PastTurn {
        seq: 72,
        excerpt: "海\n## impostor".repeat(60),
    }];
    let mixed = prepare(&room, plan.query, &hits, &past, 1024);
    assert!(mixed.contains("Beacon") && mixed.contains("## Past conversation notes"));
    assert!(mixed.contains("[turn 72]") && !mixed.contains("\n## impostor"));

    for bound in 0..=400 {
        assert!(prepare(&room, plan.query, &hits, &past, bound).len() <= bound);
        let text = prepare(&room, plan.query, &hits, &[], bound);
        assert!(text.len() <= bound);
        let viewport = Viewport {
            max_bytes: usize::MAX,
            max_tokens: bound,
        };
        assert_eq!(text, frame.render(&plan, &hits, &[], &[], viewport));
    }
    let clipped = prepare(&room, plan.query, &hits, &[], 400);
    assert!(clipped.contains("source-1"));
    assert!(clipped.ends_with('…'));
    Ok(())
}

#[test]
fn conflicting_material_cannot_borrow_identity() -> Check {
    let room = RoomKey::parse("study")?;
    let identity = Material {
        role: Role::Identity,
        source: &NonEmptyText::parse("record")?,
        body: &NonEmptyText::parse("Keeper")?,
    };
    let mut other = Material {
        role: Role::Counsel,
        ..identity
    };
    assert!(PresenceFrame::open(&room, &[], vec![identity, other]).is_err());

    let counsel = NonEmptyText::parse("advice")?;
    other.source = &counsel;
    let frame = PresenceFrame::open(
        &room,
        &[Capability::Akasha, Capability::Akasha],
        vec![other, identity, identity],
    )?;
    let text = frame.render(
        &RecallProfile::default().plan("query"),
        &[],
        &[],
        &[],
        Viewport {
            max_bytes: 1024,
            max_tokens: 1024,
        },
    );
    assert_eq!(text.matches("Akasha").count(), 1);
    assert_eq!(text.matches("Identity").count(), 1);
    assert!(
        text.find("Identity").ok_or("no identity")? < text.find("Counsel").ok_or("no counsel")?
    );
    Ok(())
}

#[test]
fn close_refuses_oversized_utf8_instead_of_truncating() {
    let mut body = "é".repeat(PRESENCE_MAX_CLOSE_BODY_BYTES / 2);
    assert_eq!(close_body(&body), Ok(body.as_str()));
    body.push('x');
    assert!(close_body(&body).is_err());
    assert!(close_body(" \n").is_err());
}

#[test]
fn consult_cannot_wake_without_a_query() -> Check {
    let room = RoomKey::parse("study")?;
    assert!(Read::new(&room, ReadMode::Wake, None, 0).is_err());
    assert_eq!(Read::new(&room, ReadMode::Wake, None, 1)?.query(), None);
    assert!(Read::new(&room, ReadMode::Consult, Some(" \n"), 1).is_err());
    assert_eq!(
        Read::new(&room, ReadMode::Consult, Some(" shore "), 1)?.query(),
        Some("shore")
    );
    Ok(())
}

#[test]
fn empty_cycle_permission_does_not_waive_wake_verification() -> Check {
    let rep = Repetition {
        number: NonZeroU32::MIN,
        occurred_on: None,
        how_it_went: NonEmptyText::parse("clear")?,
        portal_pull: NonEmptyText::parse("light")?,
        lighter: NonEmptyText::parse("dawn")?,
    };
    fn plan(operation: Write<'_>) -> WritePlan<'_> {
        WritePlan {
            owner: &CommonsOrRoomKey::Commons,
            title: "Shore",
            source_paths: &[],
            operation,
        }
    }
    let mut drawer = Drawer {
        kind: Kind::Cycle,
        activation: Activation::Wake,
        fidelity: Fidelity::Record,
        ramp: "read",
        verify_note: Some(" "),
        seed: None,
        allow_empty_cycle: true,
    };
    let validate = |drawer: &Drawer<'_>| plan(Write::Add(Drawer { ..*drawer })).validate();
    assert!(validate(&drawer).is_err());
    drawer.verify_note = Some("look for tide");
    validate(&drawer)?;
    drawer.allow_empty_cycle = false;
    assert!(validate(&drawer).is_err());
    drawer.seed = Some(&rep);
    validate(&drawer)?;
    drawer.kind = Kind::Pillar;
    assert!(validate(&drawer).is_err());
    let mut append = plan(Write::Append(&rep));
    append.validate()?;
    append.source_paths = &["source", " "];
    assert!(append.validate().is_err());
    Ok(())
}

#[test]
fn explicit_policy_and_project_lookup_outrank_tool_and_judge() {
    let mut profile = RecallProfile {
        active_project: true,
        judged: Some(Mode::Conversation),
        tool_evidence: true,
        ..Default::default()
    };
    assert_eq!(profile.plan("notes").mode, Mode::Work);
    profile.intent = Intent::Lookup;
    assert_eq!(profile.plan("memory 7").mode, Mode::Mixed);
    profile.requested = Some(Mode::Quiet);
    assert_eq!(profile.plan("memory 7").limit(), 0);
    profile.requested = Some(Mode::Conversation);
    assert_eq!(profile.plan("thanks").limit(), 0);
    assert_eq!(profile.plan("òwó").limit(), 0);
    assert_eq!(profile.plan("yipeeeeeeeeee").limit(), 0);
    assert!(profile.plan("tell me about our agreement").limit() > 0);
    assert_eq!(profile.plan(" ").limit(), 0);
}

#[test]
fn judge_cannot_duplicate_an_exact_match_or_promote_a_low_score() -> Check {
    let scores = [0.5, 0.49, 0.75, 1.0, 0.75]
        .into_iter()
        .map(UnitFraction::parse)
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(judged_order(&scores, &[3]), [2, 4, 0]);
    Ok(())
}

#[test]
fn engineering_guards_do_not_interrupt_prose_in_mixed_mode() -> Check {
    let mut rule = Trigger {
        family: Family::Coding,
        tags: &["ttsr-approved"],
        scopes: &[Scope::Text, Scope::NamedTool("edit")],
    };
    assert_eq!(rule.plan(Mode::Work)?, Some(rule.scopes.to_vec()));
    assert_eq!(
        rule.plan(Mode::Mixed)?,
        Some(vec![Scope::NamedTool("edit")])
    );
    rule.tags = &["ttsr-approved", "recall-mode:conversation"];
    assert_eq!(rule.plan(Mode::Conversation)?, None);
    rule.family = Family::Writing;
    assert_eq!(rule.plan(Mode::Conversation)?, Some(rule.scopes.to_vec()));
    rule.tags = &["ttsr-approved", "recall-mode:work", "recall-mode:unknown"];
    assert!(rule.plan(Mode::Work).is_err());
    rule.tags = &[];
    assert_eq!(rule.plan(Mode::Work)?, None);
    Ok(())
}

#[test]
fn execution_refuses_unbounded_work_and_gist_only_context() -> Check {
    let mut task = Task {
        task: &NonEmptyText::parse("change a line")?,
        target: None,
        acceptance: None,
        context: &[Context::Exact],
    };
    assert!(!Lane::SmolScout.route(&task)?.can_edit);
    assert!(Lane::Verifier.route(&task).is_err());
    let acceptance = NonEmptyText::parse("check line")?;
    task.acceptance = Some(&acceptance);
    assert!(Lane::SmolExecutor.route(&task).is_err());
    let target = NonEmptyText::parse("file")?;
    task.target = Some(&target);
    assert!(Lane::SmolExecutor.route(&task)?.can_edit);
    task.context = &[Context::Gist];
    assert!(Lane::SmolExecutor.route(&task).is_err());
    Ok(())
}
