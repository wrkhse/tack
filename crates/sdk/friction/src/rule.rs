use tack_plugin_telemetry::{Kind, Marked, Marks, Outcome, Span};

use crate::Severity;

/// How often one session may see the same deny before it is friction.
const DENIES: usize = 3;

/// How often one session may make the same call before it is friction.
const CALLS: usize = 5;

/// A repeated call is looked for among the session's last `limit` times this
/// many calls, so a cycle of up to this many different calls is found, and
/// the same call made now and then in a long session is not.
const CYCLE: usize = 4;

/// The codes of failures that are the call's, not the plugin's. A code not
/// named here is a fault, so a new one is never missed.
const ORDINARY: [&str; 4] = ["args_rejected", "invalid_args", "fs_failed", "exec_failed"];

/// When a finished run is friction: `Rule::repeated_calls(5).except("wait")`.
pub struct Rule {
    name: &'static str,
    test: Test,
    except: Vec<&'static str>,
}

enum Test {
    Fault,
    Rejected,
    Denies(usize),
    Calls(usize),
    Own(Box<dyn Fn(&Span) -> bool + Send + Sync>),
}

impl Rule {
    /// The plugin broke: it crashed, ran past its limit, was refused by its
    /// sandbox, or failed with a code not known to be the call's.
    #[must_use]
    pub const fn plugin_faults() -> Self {
        Self::new("plugin-fault", Test::Fault)
    }

    /// A call's arguments did not fit the tool's schema.
    #[must_use]
    pub const fn rejected_arguments() -> Self {
        Self::new("rejected-arguments", Test::Rejected)
    }

    /// A hook denied for the same reason `limit` times in one session.
    #[must_use]
    pub const fn recurring_denies(limit: usize) -> Self {
        Self::new("recurring-deny", Test::Denies(limit))
    }

    /// A tool was called with the same arguments `limit` times in one
    /// session, with few other calls between.
    #[must_use]
    pub const fn repeated_calls(limit: usize) -> Self {
        Self::new("repeated-calls", Test::Calls(limit))
    }

    /// The plugin's own rule, named `name`: every span `matches` accepts.
    #[must_use]
    pub fn when(
        name: &'static str,
        matches: impl Fn(&Span) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self::new(name, Test::Own(Box::new(matches)))
    }

    const fn new(name: &'static str, test: Test) -> Self {
        Self {
            name,
            test,
            except: Vec::new(),
        }
    }

    /// Leaves out the tool `name`: the plugin's own, or a harness's that a
    /// hook saw.
    #[must_use]
    pub fn except(mut self, name: &'static str) -> Self {
        self.except.push(name);
        self
    }

    /// The rule's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// How much what it matches hurts.
    #[must_use]
    pub const fn severity(&self) -> Severity {
        match self.test {
            Test::Fault => Severity::Major,
            _ => Severity::Minor,
        }
    }

    fn excepts(&self, span: &Span) -> bool {
        self.except
            .iter()
            .any(|name| span.name == *name || span.tool.as_deref() == Some(name))
    }

    /// Whether `span` is friction. `earlier` is asked for only when the rule
    /// must count.
    fn matches(&self, span: &Span, marks: &Marks, earlier: &dyn Fn() -> Vec<Marked>) -> bool {
        match &self.test {
            Test::Fault => match &span.outcome {
                Outcome::Failed(code) => !ORDINARY.contains(&code.as_str()),
                _ => false,
            },
            Test::Rejected => span.outcome == Outcome::Failed("args_rejected".to_owned()),
            Test::Denies(limit) => {
                span.outcome == Outcome::Deny
                    && marks.session.is_some()
                    && marks.reason.is_some()
                    && reaches(
                        *limit,
                        usize::MAX,
                        &earlier(),
                        |run| run.marks.session == marks.session,
                        |run| run.marks.reason == marks.reason,
                    )
            }
            Test::Calls(limit) => {
                span.kind == Kind::Tool
                    && marks.session.is_some()
                    && marks.input.is_some()
                    && reaches(
                        *limit,
                        limit.saturating_mul(CYCLE),
                        &earlier(),
                        |run| run.span.kind == Kind::Tool && run.marks.session == marks.session,
                        |run| run.span.name == span.name && run.marks.input == marks.input,
                    )
            }
            Test::Own(matches) => matches(span),
        }
    }
}

/// Whether the run that just ended is at least the `limit`th `same` one,
/// among it and the runs before it that are `near`, `window` in all.
fn reaches(
    limit: usize,
    window: usize,
    earlier: &[Marked],
    near: impl Fn(&Marked) -> bool,
    same: impl Fn(&Marked) -> bool,
) -> bool {
    let before = earlier
        .iter()
        .rev()
        .filter(|run| near(run))
        .take(window.saturating_sub(1))
        .filter(|run| same(run))
        .count();
    before.saturating_add(1) >= limit
}

/// The rules a plugin's spans are held to.
pub struct Rules(Vec<Rule>);

impl Rules {
    /// Every built-in rule at its default, with each of `own` added, or put
    /// in place of the one that shares its name.
    #[must_use]
    pub fn new(own: Vec<Rule>) -> Self {
        let mut rules = vec![
            Rule::plugin_faults(),
            Rule::rejected_arguments(),
            Rule::recurring_denies(DENIES),
            Rule::repeated_calls(CALLS),
        ];
        rules.retain(|rule| own.iter().all(|own| own.name != rule.name));
        rules.extend(own);
        Self(rules)
    }

    /// The rules the run that just ended matches. `earlier` reads the runs
    /// before it, oldest first, and is called only when a rule must count.
    pub fn matched(
        &self,
        span: &Span,
        marks: &Marks,
        earlier: impl Fn() -> Vec<Marked>,
    ) -> impl Iterator<Item = &Rule> {
        self.0
            .iter()
            .filter(move |rule| !rule.excepts(span) && rule.matches(span, marks, &earlier))
    }
}

#[cfg(test)]
mod tests {
    use tack_plugin_telemetry::{Kind, Marked, Marks, Outcome, Span};

    use super::{Rule, Rules};
    use crate::testing::{Scratch, span};

    const NONE: [&str; 0] = [];

    /// Runs in one plugin, each held to the rules as it ends.
    struct Runs {
        rules: Rules,
        scratch: Scratch,
        ended: Vec<Marked>,
    }

    impl Runs {
        fn new(own: Vec<Rule>) -> Self {
            Self {
                rules: Rules::new(own),
                scratch: Scratch::new("rules"),
                ended: Vec::new(),
            }
        }

        /// The names of the rules `span` matches in `session`.
        fn end(
            &mut self,
            span: &Span,
            session: &str,
            input: &str,
            deny: Option<&str>,
        ) -> Vec<&str> {
            let marker = self.scratch.spans().marker().expect("a marker");
            let marks = Marks {
                session: Some(marker.session("pi", session)),
                input: Some(marker.input(&input.into())),
                reason: deny.map(|reason| marker.reason(reason)),
            };
            let earlier = self.ended.clone();
            self.ended.push(Marked {
                span: span.clone(),
                marks: marks.clone(),
            });
            self.rules
                .matched(span, &marks, move || earlier.clone())
                .map(Rule::name)
                .collect()
        }

        fn call(&mut self, name: &str, session: &str, input: &str) -> Vec<&str> {
            self.end(&span(Kind::Tool, name, Outcome::Ok), session, input, None)
        }
    }

    fn failed(code: &str) -> Span {
        span(Kind::Tool, "read", Outcome::Failed(code.to_owned()))
    }

    #[test]
    fn a_fault_and_rejected_arguments_match_at_once_and_an_ordinary_failure_never() {
        let mut runs = Runs::new(Vec::new());

        for code in [
            "worker_failed",
            "deadline_passed",
            "fs_denied",
            "exec_denied",
            "never_heard_of",
        ] {
            assert_eq!(runs.end(&failed(code), "s", code, None), ["plugin-fault"]);
        }
        assert_eq!(
            runs.end(&failed("args_rejected"), "s", "a", None),
            ["rejected-arguments"]
        );
        for code in ["fs_failed", "exec_failed", "invalid_args"] {
            assert_eq!(runs.end(&failed(code), "s", code, None), NONE, "{code}");
        }
    }

    #[test]
    fn the_third_deny_for_one_reason_in_one_session_matches() {
        let mut runs = Runs::new(Vec::new());
        let mut deny = |session: &str, reason: &str| {
            let denied = span(Kind::Hook, "ToolBefore", Outcome::Deny);
            runs.end(&denied, session, "x", Some(reason)).len()
        };

        let first = [deny("s", "a"), deny("s", "a")];
        let others = [deny("s", "b"), deny("t", "a")];

        assert_eq!((first, others), ([0, 0], [0, 0]));
        assert_eq!([deny("s", "a"), deny("s", "a")], [1, 1]);
    }

    #[test]
    fn the_fifth_same_call_matches_through_a_cycle_but_not_across_sessions() {
        let mut runs = Runs::new(Vec::new());
        for _ in 0..4 {
            assert_eq!(runs.call("read", "s", "a"), NONE);
            assert_eq!(runs.call("read", "s", "b"), NONE);
            assert_eq!(runs.call("list", "s", "a"), NONE);
            assert_eq!(runs.call("read", "t", "a"), NONE);
        }

        assert_eq!(runs.call("read", "s", "a"), ["repeated-calls"]);
    }

    #[test]
    fn the_same_call_now_and_then_is_not_repeated() {
        let mut runs = Runs::new(Vec::new());

        for round in 0..8 {
            assert_eq!(runs.call("read", "s", "a"), NONE);
            for other in 0..6 {
                let input = format!("{round} {other}");
                assert_eq!(runs.call("read", "s", &input), NONE);
            }
        }
    }

    #[test]
    fn a_rule_of_the_plugin_s_adds_to_or_replaces_a_default() {
        let mut runs = Runs::new(vec![
            Rule::repeated_calls(2).except("wait"),
            Rule::when("ran-list", |span| span.name == "list"),
        ]);

        assert_eq!(runs.call("list", "s", "a"), ["ran-list"]);
        assert_eq!(runs.call("read", "s", "a"), NONE);
        assert_eq!(runs.call("read", "s", "a"), ["repeated-calls"]);
        assert_eq!(runs.call("wait", "s", "a"), NONE);
        assert_eq!(runs.call("wait", "s", "a"), NONE);
        assert_eq!(
            runs.end(&failed("worker_failed"), "s", "z", None),
            ["plugin-fault"]
        );
    }
}
