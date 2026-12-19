use super::*;

#[derive(Default)]
pub(super) struct Assembly {
    pub blocks: Vec<Block>,
    pub activities: Vec<String>,
    pub(super) warnings: AssemblyWarnings,
    pub(super) lesson_rules: Option<Value>,
    pub(super) system_prompt_appendix: Option<protocol::SystemPromptAppendix>,
    pub(super) turn_message: Option<protocol::TurnMessage>,
    boat: Option<Value>,
    counsel: Vec<Value>,
    bell_markdown: Option<String>,
    keyword_note: Option<String>,
}

impl Assembly {
    fn block(&mut self, kind: BlockKind, content: String, details: Value) {
        if !content.is_empty() {
            self.blocks.push(Block {
                kind,
                content,
                details,
                timestamp: now_ms(),
            });
        }
    }
}

pub(super) async fn ensure_appendix(
    state: &AppState,
    saved: &mut SavedSession,
    mode: protocol::RecallResolvedMode,
) -> Result<bool, String> {
    let pulse = materials::read_pulse(state)?;
    let pulse_sha256 = pulse.as_ref().map(|(_, digest)| digest.as_str());
    // Keep the system prompt appendix strictly mode-invariant so automatic
    // conversation/work transitions never bust the provider prompt cache.
    let reusable = saved.operator_card_loaded
        && saved
            .system_prompt_appendix
            .as_ref()
            .is_some_and(|cached| cached.pulse_sha256.as_deref() == pulse_sha256);

    if reusable {
        if let Some(cached) = saved.system_prompt_appendix.as_mut() {
            cached.appendix.mode = mode;
        }
        return Ok(false);
    }

    let identity = state.room_store.identity(&state.config.spirit)?;

    if !saved.operator_card_loaded {
        let card = materials::fetch_operator_card(state, &identity.room).await;
        saved.operator_card = operator_card_lines(&card);
        saved.operator_card_loaded = true;
    }

    let appendix = render::system_prompt_appendix(
        &identity,
        pulse.as_ref().map(|(body, _)| body.as_str()),
        &saved.operator_card,
        saved.wake_snapshot.as_ref(),
        mode,
    );
    saved.system_prompt_appendix = Some(cache::CachedAppendix {
        appendix,
        pulse_sha256: pulse.map(|(_, digest)| digest),
    });

    Ok(true)
}

fn operator_card_lines(materials: &[Value]) -> Vec<String> {
    materials
        .iter()
        .filter_map(|material| material["body"].as_str())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) async fn assemble(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    plan: &lessons::LessonPlan,
    saved: &mut SavedSession,
    context: &mut ContextSession,
) -> Result<Assembly, String> {
    let mut output = Assembly::default();
    context.woken |= saved.woken;
    saved.woken = context.woken;
    schedule_judges(state, meta, request, saved);
    let analysis = prepare_static_blocks(state, meta, request, saved, context, &mut output).await;
    let started_at = state.runtime.lock().await.mirrored_policy_version();
    let mut room = crate::room_state::execute(
        &state.room_store,
        &state.config.room_dir,
        &state.config.spirit,
        crate::room_state::RoomStateRequest::Read,
    )
    .map_err(|failure| failure.message)?;
    let session_policy = {
        let runtime = state.runtime.lock().await;
        runtime.overlay_room_policy(&mut room, started_at);
        runtime.policy.state_for_session(&meta.sender_session)
    };
    let mut lesson_mode = serde_json::to_value(session_policy.resolved_mode)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| text(&room["recallPolicy"]["resolvedMode"]).to_owned());
    let mut evaluation = None;

    if request.capabilities.automatic_recall {
        if let Ok(analysis) = analysis.clone() {
            match recall::evaluate(state, meta, request, saved, analysis, plan.deadline).await {
                Ok(result) => {
                    lesson_mode = text(&result.decision["resolvedMode"]).into();
                    evaluation = Some(result);
                }
                Err(error) => {
                    telemetry::record_failure(
                        state,
                        meta,
                        request,
                        None,
                        None,
                        &error,
                        "configuration_load",
                    )
                    .await;
                    output
                        .warnings
                        .push("recall_evaluation", "Recall Policy Host degraded".into());
                }
            }
        }
    }

    let mode: protocol::RecallResolvedMode = serde_json::from_value(json!(lesson_mode))
        .map_err(|error| format!("invalid resolved lesson mode: {error}"))?;
    output.lesson_rules = plan.corrected_rules(mode);
    let refresh = evaluation.as_ref().filter(|evaluation| {
        evaluation.decision["shouldRecall"] == true
            && evaluation.decision["refreshReason"].is_string()
    });
    let clear = evaluation
        .as_ref()
        .is_some_and(|evaluation| evaluation.decision["clearWorkingSet"] == true);

    if clear || refresh.is_some() {
        retire_working_set(state, meta, saved, context)?;
    }

    if refresh.is_some() && now_ms() + COMMIT_RESERVE_MS >= plan.deadline {
        return Err("automatic context commit reserve reached".into());
    }

    let recall = match refresh {
        Some(decision) => {
            recall::retrieve(
                state,
                meta,
                request,
                plan.deadline,
                decision,
                &mut output.warnings,
            )
            .await
        }
        None => {
            if let Some(evaluation) = evaluation.as_ref() {
                telemetry::record(state,meta,request,telemetry::Observation {
                    status:"skipped",route:Some(&evaluation.route),viewport:Value::Null,error:None,query:None,
                    diagnostics:json!({"planning":evaluation.planning,"policy":{"requestedMode":evaluation.policy["requestedMode"],"resolvedMode":evaluation.policy["resolvedMode"],"reason":evaluation.policy["resolutionReason"]}}),
                }).await;
            }
            let presentation = cache::latest(saved, BlockKind::RecallContext)
                .map(|block| block.details["presentation"].clone())
                .unwrap_or(Value::Null);
            Ok((None, presentation))
        }
    };

    let mut recalled = Vec::new();
    let mut recall_markdown = None;

    match recall {
        Ok((block, presentation)) => {
            recalled = materials::recalled(&presentation);
            if let Some(block) = block {
                recall_markdown = Some(block.content.clone());
                output.blocks.push(block);
                output.activities.push("automatic Recall loaded".into());
            }
        }
        Err(error) => {
            if let Err(failure) = command(
                state,
                ClientCommand::FailRefresh {
                    meta: child_meta(
                        meta,
                        &request.operation_id,
                        "failed-assembly",
                        "recall_policy",
                    ),
                    reason: error.clone(),
                },
                json!(error),
            )
            .await
            {
                output.warnings.push(
                    "recall_failure_state",
                    format!("Recall failure state unavailable: {failure}"),
                );
            }
            telemetry::record_failure(
                state,
                meta,
                request,
                evaluation.as_ref().map(|evaluation| &evaluation.route),
                evaluation
                    .as_ref()
                    .map(|evaluation| text(&evaluation.decision["query"])),
                &error,
                "request_parse",
            )
            .await;
            output
                .warnings
                .push("recall_refresh", "Recall Policy Host degraded".into());
        }
    }

    let navigation_query = refresh.map(|evaluation| text(&evaluation.decision["query"]));
    let (navigation, warnings) = orihon::prepare(
        state,
        meta,
        request,
        &lesson_mode,
        navigation_query,
        plan.deadline,
    )
    .await;

    for warning in warnings {
        output.warnings.push("orihon_navigation", warning);
    }

    if let Some(content) = navigation.as_deref() {
        if let Some(block) = output
            .blocks
            .iter_mut()
            .find(|block| block.kind == BlockKind::RecallContext)
        {
            block.content.push_str("\n\n");
            block.content.push_str(content);
        } else {
            output.block(
                BlockKind::RecallContext,
                content.to_owned(),
                json!({"authority":"provenance","source":"orihon"}),
            );
        }
    }

    if request.capabilities.top_level {
        if let Err(error) = presence(state, meta, request, recalled, saved, &mut output).await {
            output.warnings.push(
                "presence_unavailable",
                format!("Presence unavailable: {error}"),
            );
        }

        ensure_appendix(state, saved, mode).await?;
        output.system_prompt_appendix = saved
            .system_prompt_appendix
            .as_ref()
            .map(|cached| cached.appendix.clone());

        let mode_note = saved
            .last_mode
            .and_then(|previous| render::mode_transition_note(previous, mode));

        if request.deliver_turn_message || saved.last_mode.is_none() {
            saved.last_mode = Some(mode);
        }

        let message = render::turn_message(
            &[
                mode_note.as_deref(),
                output.keyword_note.as_deref(),
                output.bell_markdown.as_deref(),
                recall_markdown.as_deref(),
                navigation.as_deref(),
            ],
            saved.last_turn_hash.as_deref(),
        );

        if request.deliver_turn_message {
            if let Some(ref message) = message {
                saved.last_turn_hash = Some(message.hash.clone());
                saved.last_turn_message = Some(cache::CachedTurnMessage {
                    turn_id: request.turn_id.clone(),
                    message: message.clone(),
                });
            }
        }

        output.turn_message = message;
    }

    Ok(output)
}

pub(super) fn retire_working_set(
    state: &AppState,
    meta: &CommandMeta,
    saved: &mut SavedSession,
    context: &mut ContextSession,
) -> Result<(), String> {
    if !cache::retire_recall(saved) {
        return Ok(());
    }

    context.saved = Some(saved.clone());
    // Persist removal before retrieval can fail or exhaust the outer deadline.
    cache::commit(state, &meta.sender_session, saved)
        .map_err(|error| format!("Recall retirement journal failed: {error}"))?;

    Ok(())
}

pub(super) async fn refresh_wake_for_replay(
    state: &AppState,
    meta: &CommandMeta,
    saved: &mut SavedSession,
    context: &mut ContextSession,
) -> Result<bool, String> {
    let mut scratch = Assembly::default();

    Ok(wake_into(state, meta, &[], saved, context, &mut scratch).await)
}

async fn wake(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    saved: &mut SavedSession,
    context: &mut ContextSession,
    output: &mut Assembly,
) {
    let existing = if saved.wake_refresh_pending {
        &[][..]
    } else {
        &request.existing_block_kinds[..]
    };

    wake_into(state, meta, existing, saved, context, output).await;
}

async fn wake_into(
    state: &AppState,
    meta: &CommandMeta,
    existing_block_kinds: &[BlockKind],
    saved: &mut SavedSession,
    context: &mut ContextSession,
    output: &mut Assembly,
) -> bool {
    let mut snapshot = saved.wake_snapshot.clone().unwrap_or_default();
    let mut wake_updated = false;
    let mut state_changed = false;

    if !existing_block_kinds.contains(&BlockKind::WakeContext) {
        let wake = organ(state, meta, OrganOperation::PaperBoatWake, json!({})).await;
        let mut letter = String::new();
        let mut details =
            json!({"title":null,"source_path":null,"memory_id":null,"quest_board":false});

        match wake {
            Ok(wake) if wake["ok"] == true => {
                if wake["found"] == true {
                    if let Some(rendered) = render::paper_boat_markdown(&wake) {
                        letter = rendered.clone();
                        snapshot.paper_boat = Some(rendered);
                        saved.wake_snapshot = Some(snapshot.clone());
                        saved.system_prompt_appendix = None;
                        wake_updated = true;
                    }
                    output.boat = materials::boat(&wake);
                    details["title"] = wake["title"].clone();
                    details["source_path"] = wake["source_path"].clone();
                    details["memory_id"] = wake["id"].clone();
                }

                saved.woken = true;
                saved.wake_refresh_pending = false;
                context.woken = true;
                state_changed = true;

                // Persist the boat inside the wake snapshot before later stages can time out.
                if cache::commit(state, &meta.sender_session, saved).is_err() {
                    output
                        .warnings
                        .push("wake_checkpoint", "wake receipt durability degraded".into());
                    record_point(
                        state.insula_binding.as_ref(),
                        "host",
                        "host",
                        "context_memo_write",
                        OutcomeClass::Degraded,
                        Some("wake_checkpoint"),
                        None,
                    );
                }
            }
            _ => output
                .warnings
                .push("paper_boat_unavailable", "paper boat unavailable".into()),
        }

        let board = organ(
            state,
            meta,
            OrganOperation::QuestBoard,
            json!({"states":["offered","claimed"],"limit":10}),
        )
        .await
        .map(|value| materials::board(&value))
        .unwrap_or_default();

        if !board.is_empty() {
            snapshot.quest_board = Some(board.clone());
            wake_updated = true;
        }

        details["quest_board"] = json!(!board.is_empty());
        let content = [letter.trim_end(), &board]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        output.block(BlockKind::WakeContext, content, details);
    }

    if !existing_block_kinds.contains(&BlockKind::AnamnesisWake) {
        match organ(
            state,
            meta,
            OrganOperation::Anamnesis,
            json!({"mode":"wake"}),
        )
        .await
        {
            Ok(result) => {
                let content = render::anamnesis_markdown(&result);

                if !content.is_empty() {
                    snapshot.anamnesis_wake = Some(content.clone());
                    wake_updated = true;
                }

                output.counsel = materials::counsel(&content);
                output.block(
                    BlockKind::AnamnesisWake,
                    content,
                    json!({"mode":"wake","warnings":result["warnings"]}),
                );
            }
            Err(_) => output
                .warnings
                .push("anamnesis_wake", "Anamnesis wake unavailable".into()),
        }
    }

    if wake_updated {
        saved.wake_snapshot = Some(snapshot);
        saved.system_prompt_appendix = None;
        state_changed = true;
    }

    state_changed
}

async fn bell(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    output: &mut Assembly,
) -> Result<(), String> {
    let projection = command(
        state,
        ClientCommand::ProjectHallwayInbox {
            meta: child_meta(meta, &request.operation_id, "bell", "hallway"),
        },
        Value::Null,
    )
    .await?;
    let inbox = &projection["inbox"];

    if projection["changed"] != true || inbox["ok"] != true {
        return Ok(());
    }

    let Some(content) = render::hallway_bell_markdown(inbox, &state.config.room) else {
        return Ok(());
    };

    output.bell_markdown = Some(content.clone());
    let hallways: Vec<Value> = array(&inbox["hallways"]).iter().map(|entry| json!({
        "hallway":text(&entry["hallway"]),"unread":entry["unread"].as_u64().unwrap_or_default(),
        "mentions":entry["mentions"].as_u64().unwrap_or_default(),
        "notificationRevision":entry["notificationRevision"].as_u64().unwrap_or_default(),
        "notifications":array(&entry["notifications"]).iter().map(|notification|json!({
            "messageId":notification["messageId"].as_u64().unwrap_or_default(),
            "sequence":notification["sequence"].as_u64().unwrap_or_default(),"thread":text(&notification["thread"])
        })).collect::<Vec<_>>()
    })).collect();
    output.block(
        BlockKind::HallwayBell,
        content,
        json!({"hallways":hallways}),
    );

    Ok(())
}

async fn presence(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    recalled: Vec<Value>,
    saved: &mut SavedSession,
    output: &mut Assembly,
) -> Result<(), String> {
    let identity = state.room_store.identity(&state.config.spirit)?;
    let body = clip(&render::room_summary(&identity), 4096);
    let material = materials::material(
        "identity:active-spirit".into(),
        json!({"kind":"identity","source":"active_spirit.md","sha256":format!("{:x}",Sha256::digest(body.as_bytes()))}),
        "identity",
        body,
        1000,
    );
    let generation = saved.generation.clone();
    let frame = if let Some(prior) = &request.prior_presence {
        json!({"frameId":prior.frame_id,"rendered":prior.frame_rendered,"version":prior.frame_version.unwrap_or(1)})
    } else {
        let identity_materials = vec![material];
        let relationship = materials::pulse(state)?.into_iter().collect::<Vec<_>>();
        let continuity = materials::fetch_operator_card(state, &identity.room).await;

        if !saved.operator_card_loaded {
            saved.operator_card = operator_card_lines(&continuity);
            saved.operator_card_loaded = true;
        }

        let input = json!({"binding":{"room":identity.room,"spirit":identity.spirit,"operator":identity.operator,"session":meta.sender_session},"identity":identity_materials,"relationship":relationship,"continuity":continuity,"anamnesis":output.counsel,"previousBoat":output.boat,"uncertainties":[]});
        let typed = serde_json::from_value(input.clone())
            .map_err(|error| format!("invalid Presence material: {error}"))?;
        let answer = command(
            state,
            ClientCommand::PresenceOpen {
                meta: child_meta(meta, &format!("presence-open:{generation}"), "", "presence"),
                request: typed,
            },
            input,
        )
        .await?;
        answer["result"]["value"].clone()
    };

    if text(&frame["frameId"]).is_empty() {
        return Err("Presence open returned no frame".into());
    }

    let input = json!({"frameId":frame["frameId"],"frameVersion":frame["version"],"turnId":request.turn_id,"userText":request.prompt,"recalled":recalled,"lessons":[],"directives":materials::directives(&identity.spirit,&identity.operator)});
    let typed = serde_json::from_value(input.clone())
        .map_err(|error| format!("invalid Presence turn: {error}"))?;
    let answer = command(
        state,
        ClientCommand::PresenceCompile {
            meta: child_meta(
                meta,
                &format!("presence-compile:{generation}:{}", request.turn_id),
                "",
                "presence",
            ),
            request: typed,
        },
        input,
    )
    .await?;
    let contract = &answer["result"]["value"];
    let contract_id = text(&contract["contractId"]);

    if contract_id.is_empty() {
        return Err("Presence compile returned no contract".into());
    }

    let details = json!({
        "frameId": frame["frameId"],
        "frameVersion": frame["version"],
        "contractId": contract_id,
        "turnId": request.turn_id,
    });
    let content = format!(
        "Presence active: {} with {} in room {}.",
        identity.spirit, identity.operator, identity.room
    );
    output.block(BlockKind::PresenceContext, content, details);
    output.activities.push(format!(
        "Presence loaded: {}/v{}",
        text(&frame["frameId"]),
        frame["version"]
    ));

    Ok(())
}

fn schedule_judges(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    saved: &SavedSession,
) {
    if !request.native_user {
        return;
    }
    let Some((operator, assistant, titles)) = previous(request, saved) else {
        return;
    };
    let state = state.clone();
    let tracker = state.tasks.clone();
    let meta = meta.clone();
    let turn = request.operation_id.clone();
    let reply = request.prompt.clone();
    let credential = request.credential.clone();
    let parent = request.previous_request.clone();
    tracker.spawn(async move {
        let deadline = Some(now_ms()+5_000);
        let verdict = judge(&state,JudgmentRequest::TurnVerdict {operator_message:operator.clone(),assistant_turn:assistant.clone(),operator_reply:reply.clone(),recall_titles:titles,credential:credential.clone(),deadline});
        let mode = async {
            let policy = judge(&state,JudgmentRequest::ModePolicy).await?;
            let result = judge(&state,JudgmentRequest::ModeScore {operator_message:operator,assistant_turn:assistant,operator_reply:reply,credential,deadline}).await?;
            if result["status"] == "scored" && policy["mode"] == "active" {
                let judged = serde_json::from_value(json!({"mode":result["mode"],"source":"jev","revision":policy["revision"]})).map_err(|error| error.to_string())?;
                command(&state,ClientCommand::JudgedMode {meta:child_meta(&meta,&turn,"judged-mode","recall_policy"),judged},result.clone()).await?;
            }
            Ok::<Value,String>(result)
        };
        tokio::select! {
            _ = state.cancellation.cancelled() => {},
            _ = async {
                let (verdict, mode) = tokio::join!(verdict,mode);
                if let Ok(result) = verdict { observations::judgment(&state,&meta,parent.as_ref(),false,&result).await; }
                if let Ok(result) = mode { observations::judgment(&state,&meta,parent.as_ref(),true,&result).await; }
            } => {},
        }
    });
}

pub(super) fn previous(
    request: &ContextPrepareRequest,
    saved: &SavedSession,
) -> Option<(String, String, Vec<String>)> {
    let end = request
        .history
        .iter()
        .position(|turn| turn.turn_id.as_deref() == Some(&request.turn_id))?;
    let mut assistant = None;
    let mut operator = String::new();
    let mut key = None;
    for turn in request.history[..end].iter().rev() {
        if turn.kind == HistoryKind::Assistant
            && assistant.is_none()
            && !turn.text.trim().is_empty()
        {
            assistant = Some(turn.text.trim().to_owned());
            continue;
        }
        if turn.kind == HistoryKind::User {
            assistant.as_ref()?;
            operator = turn.text.trim().into();
            key = turn.turn_id.as_deref();
            break;
        }
    }
    let assistant = assistant?;
    let block = saved
        .turns
        .iter()
        .find(|turn| Some(turn.turn_id.as_str()) == key)
        .and_then(|turn| {
            turn.blocks
                .iter()
                .find(|block| block.kind == BlockKind::RecallContext)
        });
    let titles = block
        .and_then(|block| {
            let presentation = &block.details["presentation"];

            if presentation.is_object() {
                return Some(presentation.clone());
            }

            let start = block.content.find('{')?;
            let end = block.content.rfind('}')?;
            serde_json::from_str::<Value>(block.content.get(start..=end)?).ok()
        })
        .map(|value| {
            let mut titles: Vec<String> = array(&value["canonMatches"])
                .iter()
                .filter_map(|row| row["termKey"].as_str())
                .map(|key| format!("canon: {key}"))
                .collect();
            titles.extend(
                array(&value["retrievalCandidates"])
                    .iter()
                    .filter_map(|row| row["title"].as_str())
                    .map(str::to_owned),
            );
            titles
        })
        .unwrap_or_default();
    Some((operator, assistant, titles))
}

async fn prepare_static_blocks(
    state: &AppState,
    meta: &CommandMeta,
    request: &ContextPrepareRequest,
    saved: &mut SavedSession,
    context: &mut ContextSession,
    output: &mut Assembly,
) -> Result<hearth::context::ContextAnalysis, String> {
    let analysis = recall::analysis(state, meta, request, Vec::new()).await;

    if analysis.is_ok() {
        if !request
            .existing_block_kinds
            .contains(&BlockKind::RoomContext)
        {
            if let Ok(identity) = state.room_store.identity(&state.config.spirit) {
                output.block(
                    BlockKind::RoomContext,
                    render::room_summary(&identity),
                    Value::Null,
                );
            }
        }
    } else {
        output
            .warnings
            .push("context_analysis", "Context Host degraded".into());
    }

    if (request.fresh_conversation || saved.wake_refresh_pending) && !saved.woken {
        wake(state, meta, request, saved, context, output).await;
    }


    if let Ok(analysis) = &analysis {
        if let Some(keyword) = &analysis.keyword_reminder {
            if !request
                .existing_block_kinds
                .contains(&BlockKind::KeywordDirective)
            {
                output.keyword_note = Some(keyword.text.clone());
                output.block(
                    BlockKind::KeywordDirective,
                    keyword.text.clone(),
                    json!({"keywords":keyword.keywords}),
                );
            }
        }
    }

    if bell(state, meta, request, output).await.is_err() {
        output
            .warnings
            .push("hallway_bell", "Hallway Bell unavailable".into());
    }

    analysis
}
