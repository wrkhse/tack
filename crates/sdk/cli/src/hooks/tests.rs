use serde_json::{Value, json};
use tack_core::{HookName, Verdict};

use super::log::line;
use super::{Event, Outcome, command, respond};
use crate::install::Harness;
use crate::manifest::HookInfo;

const BEFORE: HookName = HookName::ToolBefore;
const AFTER: HookName = HookName::ToolAfter;

fn answering(hook: HookName) -> Vec<HookInfo> {
    vec![HookInfo {
        hook,
        observe: false,
        only: None,
        limit: tack_plugin::DEFAULT_LIMIT,
    }]
}

fn claude_write(path: &str) -> String {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": path },
    })
    .to_string()
}

fn claude_wrote(path: &str) -> String {
    json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": path },
        "tool_response": { "success": true },
    })
    .to_string()
}

/// The answer to `input` for `hook` when the handler gives `outcome`, and
/// the event it saw, if it ran.
fn answer(
    harness: Harness,
    hook: Option<HookName>,
    input: &str,
    answered: &[HookInfo],
    outcome: Outcome,
) -> (String, Option<Event>) {
    let mut seen = None;
    let text = respond(harness, hook, input, answered, |event: &Event| {
        seen = Some(Event {
            hook: event.hook,
            payload: event.payload.clone(),
            call: event.call.clone(),
        });
        outcome
    });
    (text, seen)
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

#[test]
fn claude_and_codex_tool_events_reach_their_hooks_with_tool_input_and_result() {
    // Codex has no `Write`: its call is of no kind.
    for (harness, kinds) in [
        (Harness::Claude, json!(["write"])),
        (Harness::Codex, json!([])),
    ] {
        let (_, before) = answer(
            harness,
            Some(BEFORE),
            &claude_write("/a"),
            &answering(BEFORE),
            Ok(Verdict::allow()),
        );
        let (_, after) = answer(
            harness,
            Some(AFTER),
            &claude_wrote("/a"),
            &answering(AFTER),
            Ok(Verdict::allow()),
        );

        assert_eq!(
            before,
            Some(Event {
                hook: BEFORE,
                payload: json!({
                    "tool": "Write",
                    "kinds": kinds,
                    "input": { "file_path": "/a" },
                }),
                call: None,
            })
        );
        assert_eq!(
            after,
            Some(Event {
                hook: AFTER,
                payload: json!({
                    "tool": "Write",
                    "kinds": kinds,
                    "input": { "file_path": "/a" },
                    "result": { "success": true },
                }),
                call: None,
            })
        );
    }
}

#[test]
fn a_command_names_its_hook_and_an_other_event_is_not_it() {
    let (text, seen) = answer(
        Harness::Claude,
        Some(AFTER),
        &claude_write("/a"),
        &answering(AFTER),
        Ok(Verdict::deny("ran")),
    );
    let (bare, unnamed) = answer(
        Harness::Claude,
        None,
        &claude_write("/a"),
        &answering(BEFORE),
        Ok(Verdict::deny("ran")),
    );

    assert_eq!((text.as_str(), seen), ("", None));
    assert_eq!((bare.as_str(), unnamed), ("", None));
}

#[test]
fn a_deny_is_each_harness_own_refusal() {
    let deny = || Ok(Verdict::deny("no"));
    let (claude, _) = answer(
        Harness::Claude,
        Some(BEFORE),
        &claude_write("/a"),
        &answering(BEFORE),
        deny(),
    );
    let (after, _) = answer(
        Harness::Codex,
        Some(AFTER),
        &claude_wrote("/a"),
        &answering(AFTER),
        deny(),
    );
    let (pi, _) = answer(
        Harness::Pi,
        None,
        r#"{"hook":"ToolBefore","payload":{"tool":"write","input":{}}}"#,
        &answering(BEFORE),
        deny(),
    );

    assert_eq!(
        parsed(&claude),
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "no",
        } })
    );
    assert_eq!(
        parsed(&after),
        json!({ "decision": "block", "reason": "no" })
    );
    assert_eq!(parsed(&pi), json!({ "verdict": "deny", "reason": "no" }));
}

#[test]
fn a_rewrite_replaces_the_input_before_and_the_result_after() {
    let before = || {
        Ok(Verdict::Rewrite {
            hook: BEFORE,
            payload: json!({ "tool": "Write", "input": { "file_path": "/b" } }),
        })
    };
    let after = Ok(Verdict::Rewrite {
        hook: AFTER,
        payload: json!({ "tool": "Write", "input": {}, "result": "rewritten" }),
    });
    let (claude, _) = answer(
        Harness::Claude,
        Some(BEFORE),
        &claude_write("/a"),
        &answering(BEFORE),
        before(),
    );
    let (codex, _) = answer(
        Harness::Codex,
        Some(BEFORE),
        &claude_write("/a"),
        &answering(BEFORE),
        before(),
    );
    let (result, _) = answer(
        Harness::Claude,
        Some(AFTER),
        &claude_wrote("/a"),
        &answering(AFTER),
        after,
    );

    assert_eq!(
        parsed(&claude),
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "updatedInput": { "file_path": "/b" },
        } })
    );
    assert_eq!(
        parsed(&codex)["hookSpecificOutput"]["permissionDecision"],
        json!("allow")
    );
    assert_eq!(
        parsed(&result),
        json!({ "decision": "block", "reason": "rewritten" })
    );
}

#[test]
fn a_failing_tool_hook_denies_the_call_by_name() {
    let (text, _) = answer(
        Harness::Claude,
        Some(BEFORE),
        &claude_write("/a"),
        &answering(BEFORE),
        Err("boom".to_owned()),
    );

    assert_eq!(
        parsed(&text)["hookSpecificOutput"]["permissionDecisionReason"],
        json!("hook ToolBefore failed: boom")
    );
}

#[test]
fn an_observed_hook_runs_but_its_verdict_is_ignored() {
    let observed = [HookInfo {
        hook: BEFORE,
        observe: true,
        only: None,
        limit: tack_plugin::DEFAULT_LIMIT,
    }];

    let (text, seen) = answer(
        Harness::Claude,
        Some(BEFORE),
        &claude_write("/a"),
        &observed,
        Ok(Verdict::deny("no")),
    );
    let (failed, _) = answer(
        Harness::Claude,
        Some(BEFORE),
        &claude_write("/a"),
        &observed,
        Err("boom".to_owned()),
    );

    assert!(seen.is_some());
    assert_eq!((text.as_str(), failed.as_str()), ("", ""));
}

#[test]
fn an_unanswered_or_unknown_event_is_allowed_without_running_a_handler() {
    let unknown = json!({ "hook_event_name": "SessionStart" }).to_string();
    let cases = [
        (Harness::Claude, claude_write("/a"), Vec::new()),
        (Harness::Codex, unknown, answering(BEFORE)),
        (Harness::Opencode, "not json".to_owned(), answering(BEFORE)),
    ];

    for (harness, input, answered) in cases {
        let (text, seen) = answer(
            harness,
            Some(BEFORE),
            &input,
            &answered,
            Ok(Verdict::deny("ran")),
        );

        assert_eq!(seen, None);
        let allowed =
            matches!(harness, Harness::Opencode) && parsed(&text) == json!({ "verdict": "allow" });
        assert!(text.is_empty() || allowed, "{text}");
    }
}

#[test]
fn an_allow_is_empty_output_for_command_hooks() {
    assert_eq!(
        command::answer(Harness::Claude, BEFORE, &Verdict::allow()),
        ""
    );
    assert_eq!(
        command::answer(Harness::Codex, AFTER, &Verdict::allow()),
        ""
    );
}

#[test]
fn a_log_line_names_the_harness_hook_tool_and_answer() {
    let event = Event {
        hook: BEFORE,
        payload: json!({ "tool": "Write", "kinds": ["write"], "input": {} }),
        call: None,
    };

    assert_eq!(
        line(Harness::Pi, &event, &Ok(Verdict::deny("no")), 3_725),
        "01:02:05 pi ToolBefore Write [write] deny: no"
    );
    assert_eq!(
        line(Harness::Codex, &event, &Err("boom".to_owned()), 0),
        "00:00:00 codex ToolBefore Write [write] failed, call denied: boom"
    );
}

#[test]
fn an_event_is_read_up_to_the_message_cap_and_no_further() {
    let at_cap = "x".repeat(crate::MAX_MESSAGE);
    let past_cap = "x".repeat(crate::MAX_MESSAGE + 1);

    assert_eq!(
        super::read(at_cap.as_bytes()).map(|text| text.len()).ok(),
        Some(crate::MAX_MESSAGE)
    );
    assert!(super::read(past_cap.as_bytes()).is_err());
}

#[test]
fn the_log_keeps_appending_below_its_cap_and_starts_again_past_it() {
    let folder = crate::testing::Scratch::new("hook-log");
    let log = super::log::Log::new(Some(folder.0.join("fs")));
    let path = folder.0.join("fs/hooks.log");
    let event = Event {
        hook: HookName::ToolBefore,
        payload: json!({ "tool": "Write" }),
        call: None,
    };
    std::fs::create_dir_all(folder.0.join("fs")).expect("folder");

    std::fs::write(&path, "x".repeat(4096)).expect("log");
    log.record(Harness::Pi, &event, &Ok(Verdict::allow()));
    let kept = std::fs::read_to_string(&path).expect("log");
    std::fs::write(
        &path,
        "x".repeat(usize::try_from(super::log::MAX_LOG).expect("cap")),
    )
    .expect("log");
    log.record(Harness::Pi, &event, &Ok(Verdict::allow()));
    let fresh = std::fs::read_to_string(&path).expect("log");

    assert!(kept.starts_with(&"x".repeat(4096)), "the log was emptied");
    assert!(kept.ends_with(" pi ToolBefore Write allow\n"), "{kept}");
    assert!(
        fresh.ends_with(" pi ToolBefore Write allow\n") && !fresh.starts_with('x'),
        "{fresh}"
    );
}

#[test]
fn the_log_time_is_the_clock_not_zero() {
    // 2023-11-14: any clock tack runs under is past it.
    assert!(super::log::now() > 1_700_000_000);
}

#[test]
fn a_log_line_without_kinds_names_none() {
    let event = Event {
        hook: BEFORE,
        payload: json!({ "tool": "mcp_x", "kinds": [], "input": {} }),
        call: None,
    };

    assert_eq!(
        line(Harness::Pi, &event, &Ok(Verdict::allow()), 0),
        "00:00:00 pi ToolBefore mcp_x allow"
    );
}

#[test]
fn prompt_stop_and_permission_events_reach_their_hooks() {
    let prompt = json!({ "hook_event_name": "UserPromptSubmit", "prompt": "hi" }).to_string();
    let stop = json!({ "hook_event_name": "Stop", "last_assistant_message": "done" }).to_string();
    let empty = json!({ "hook_event_name": "Stop", "last_assistant_message": "" }).to_string();
    let asked = json!({
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "ls" },
    })
    .to_string();
    let seen = |hook, input: &str| {
        answer(
            Harness::Codex,
            Some(hook),
            input,
            &answering(hook),
            Ok(Verdict::allow()),
        )
        .1
        .map(|event| event.payload)
    };

    assert_eq!(
        seen(HookName::Prompt, &prompt),
        Some(json!({ "text": "hi" }))
    );
    assert_eq!(
        seen(HookName::Message, &prompt),
        Some(json!({ "role": "user", "text": "hi" }))
    );
    assert_eq!(
        seen(HookName::Message, &stop),
        Some(json!({ "role": "assistant", "text": "done" }))
    );
    assert_eq!(seen(HookName::Message, &empty), None);
    assert_eq!(
        seen(HookName::Idle, &stop),
        Some(json!({ "nudged": false }))
    );
    assert_eq!(seen(HookName::Idle, &prompt), None);
    assert_eq!(
        seen(HookName::Ask, &asked),
        Some(json!({ "tool": "Bash", "input": { "command": "ls" } }))
    );
}

#[test]
fn a_denied_prompt_is_blocked_and_a_denied_question_refused() {
    let deny = Verdict::deny("no");

    assert_eq!(
        parsed(&command::answer(Harness::Claude, HookName::Prompt, &deny)),
        json!({ "decision": "block", "reason": "no" })
    );
    assert_eq!(
        parsed(&command::answer(Harness::Codex, HookName::Ask, &deny)),
        json!({ "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": { "behavior": "deny", "message": "no" },
        } })
    );
}

#[test]
fn a_nudge_continues_the_turn_once_per_user_message() {
    let stop =
        |active: bool| json!({ "hook_event_name": "Stop", "stop_hook_active": active }).to_string();
    let answered = |harness, active| {
        respond(
            harness,
            Some(HookName::Idle),
            &stop(active),
            &answering(HookName::Idle),
            |event| Ok(super::once(event, tack_core::Nudge::say("go on").into())),
        )
    };

    assert_eq!(
        parsed(&answered(Harness::Codex, false)),
        json!({ "decision": "block", "reason": "go on" })
    );
    assert_eq!(
        parsed(&answered(Harness::Claude, false)),
        json!({ "hookSpecificOutput": {
            "hookEventName": "Stop",
            "additionalContext": "go on",
        } })
    );
    assert_eq!(answered(Harness::Codex, true), "");
    assert_eq!(answered(Harness::Claude, true), "");
}

#[test]
fn verdicts_an_event_cannot_take_leave_it_as_it_was() {
    assert_eq!(
        command::answer(Harness::Codex, HookName::Idle, &Verdict::deny("no")),
        ""
    );
    assert_eq!(
        command::answer(Harness::Claude, HookName::Message, &Verdict::deny("no")),
        ""
    );
}

#[test]
fn a_failing_event_hook_keeps_the_event() {
    let prompt = json!({ "hook_event_name": "UserPromptSubmit", "prompt": "hi" }).to_string();
    let answered = |outcome| {
        answer(
            Harness::Codex,
            Some(HookName::Prompt),
            &prompt,
            &answering(HookName::Prompt),
            outcome,
        )
        .0
    };
    let event = Event {
        hook: HookName::Idle,
        payload: json!({}),
        call: None,
    };

    assert_eq!(
        answered(Err("boom".to_owned())),
        answered(Ok(Verdict::allow()))
    );
    assert_eq!(
        line(Harness::Pi, &event, &Err("boom".to_owned()), 0),
        "00:00:00 pi Idle failed, event kept: boom"
    );
}

#[test]
fn a_hook_a_harness_lacks_is_named_with_every_such_harness() {
    async fn ask(_: tack_core::Ask, _: tack_plugin::Cx) -> Result<Verdict, tack_core::Deny> {
        Ok(Verdict::allow())
    }
    async fn gate(
        _: tack_core::ToolBefore,
        _: tack_plugin::Cx,
    ) -> Result<Verdict, tack_core::Deny> {
        Ok(Verdict::allow())
    }

    let lines = super::missing("p", &[tack_plugin::hook!(gate), tack_plugin::hook!(ask)]);

    assert_eq!(lines, ["p: hook Ask has no event in pi"]);
    for hook in HookName::ALL {
        assert!(!super::lacking(hook).contains(&Harness::Opencode), "{hook}");
    }
}

#[test]
fn a_hook_runs_only_once_the_user_grants_what_it_needs() {
    async fn reads(
        _: tack_core::Idle,
        _: tack_plugin::Cx,
        _: tack_plugin::ReadFiles,
        _: tack_plugin::Exec,
    ) -> Result<tack_core::Nudge, tack_core::Deny> {
        Ok(tack_core::Nudge::allow())
    }
    let hooks = [tack_plugin::hook!(reads)];
    let folder = |path: &str| std::collections::BTreeSet::from([std::path::PathBuf::from(path)]);
    let none = std::collections::BTreeSet::new;
    let read = tack_core::Grants::new(folder("/r"), none(), none()).expect("grants");
    let both = tack_core::Grants::new(folder("/r"), none(), folder("/bin/ocr")).expect("grants");

    assert_eq!(
        super::ungranted(&hooks, &tack_core::Grants::default(), HookName::Idle),
        [tack_core::Need::FsRead, tack_core::Need::Exec]
    );
    assert_eq!(
        super::ungranted(&hooks, &read, HookName::Idle),
        [tack_core::Need::Exec]
    );
    assert_eq!(super::ungranted(&hooks, &both, HookName::Idle), []);
    assert_eq!(
        super::ungranted(&hooks, &tack_core::Grants::default(), HookName::Ask),
        []
    );
}

#[test]
fn two_plugins_that_see_one_call_share_its_trace_and_keep_none_of_its_content() {
    let folder = crate::testing::Scratch::new("trace");
    let input = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "s1",
        "tool_use_id": "toolu_1",
        "tool_name": "Write",
        "tool_input": { "file_path": "/secret-path", "content": "secret-text" },
    })
    .to_string();
    let spans = |plugin: &'static str| {
        let log = tack_plugin_telemetry::SpanLog::new(Some(folder.0.join(plugin)));
        let recorder = crate::spans::Recorder::new(
            plugin,
            crate::telemetry::Outlet::new(
                log.clone(),
                Vec::new(),
                tack_plugin_grants::GrantsFile::locate("p", |_| Some(folder.0.clone().into()))
                    .expect("a home"),
            ),
            crate::friction::Friction::new(log.clone(), Vec::new(), None),
        );
        respond(
            Harness::Claude,
            Some(BEFORE),
            &input,
            &answering(BEFORE),
            |event| {
                recorder
                    .hook(Harness::Claude, event, || {
                        Ok(Verdict::deny("no /secret-path")).into()
                    })
                    .map_err(|error| error.to_string())
            },
        );
        log.last(9, |_| true).expect("spans")
    };

    let [one, two] = ["one", "two"].map(|plugin| spans(plugin).pop().expect("one span"));

    assert_eq!(one.trace_id, two.trace_id);
    assert_eq!(one.parent_id, two.parent_id);
    assert_ne!(one.span_id, two.span_id);
    assert_eq!(
        (one.name.as_str(), one.tool.as_deref(), &one.outcome),
        (
            "ToolBefore",
            Some("Write"),
            &tack_plugin_telemetry::Outcome::Deny
        )
    );
    let kept = std::fs::read_to_string(folder.0.join("one/spans.jsonl")).expect("log");
    assert!(!kept.contains("secret"), "{kept}");
}

#[test]
fn a_script_s_event_carries_its_call_s_ids() {
    let event = |text: &str| serde_json::from_str::<Event>(text).ok();

    let tool = event(
        r#"{"hook":"ToolAfter","payload":{"tool":"read"},"call":{"session":"ses_1","id":"c1"}}"#,
    );
    let idle = event(r#"{"hook":"Idle","payload":{}}"#);

    assert_eq!(
        tool.and_then(|event| event.call),
        Some(super::Call {
            session: "ses_1".to_owned(),
            id: "c1".to_owned(),
        })
    );
    assert_eq!(idle.map(|event| event.call), Some(None));
}

#[test]
fn a_skipped_hook_is_logged_with_what_it_needs() {
    let event = Event {
        hook: HookName::ToolAfter,
        payload: json!({ "tool": "read" }),
        call: None,
    };

    assert_eq!(
        super::log::skipped(
            Harness::Opencode,
            &event,
            &[tack_core::Need::FsWrite, tack_core::Need::Exec],
            61
        ),
        "00:01:01 opencode ToolAfter read not granted: FsWrite, Exec"
    );
}
