// Whatever happens on GitHub and Slack, in whatever order, between polls or during one, and whichever request fails:
// everything is told once, and nothing is told that did not happen.
import {
  assert,
  choice,
  expect,
  host,
  test,
  type Choice,
} from "@anomaly/tear/mbt";
import {
  Sites,
  type Change,
  type Fault,
  type Poll,
  type Polled,
} from "./sites";

type Act = Change | Poll;
type Check = { now: string; told: boolean };
interface State {
  /** A trial stays with the source of its first step, since they have nothing to do with each other. */
  about?: Poll["what"];
  owed: Record<"pr" | "thread", string[]>;
  checks: Record<string, Check>;
  stirred: boolean;
  issues: Record<string, { labelled: boolean; open: boolean }>;
  matched: string[];
  ended: boolean;
  over: boolean;
}

let sites: Promise<Sites> | undefined;
const world = host<Sites, Act, Polled | null, null>({
  async open() {
    const s = await (sites ??= Sites.start().then(
      (s) => (process.on("exit", () => s.stop()), s),
    ));
    await s.reset();
    return s;
  },
  async act(s, a) {
    if (a.op === "poll") return s.run(a);
    await s.change(a);
    return null;
  },
  observe: () => null,
});

function changes(s: State, text: string): Record<Poll["what"], Change[]> {
  const issues = Object.entries(s.issues).flatMap(([n, i]): Change[] => [
    { op: i.labelled ? "unlabel" : "label", issue: Number(n) },
    { op: i.open ? "close" : "reopen", issue: Number(n) },
  ]);
  const checks = Object.entries(s.checks).flatMap(([name, c]) =>
    (["failure", "success", "running"] as const)
      .filter((to) => to !== c.now)
      .map((to): Change => ({ op: "check", name, to })),
  );
  return {
    pr: s.ended
      ? []
      : [
          { op: "review", text },
          { op: "line", text },
          { op: "comment", text },
          ...checks,
          { op: "push" },
          { op: "end" },
        ],
    issues,
    thread: [
      { op: "reply", text },
      { op: "elsewhere", text },
    ],
  };
}

function note(s: State, c: Change) {
  if (c.op === "review" || c.op === "line" || c.op === "comment")
    s.owed.pr.push(c.text);
  else if (c.op === "reply") s.owed.thread.push(c.text);
  else if (c.op === "check")
    Object.assign(s, { stirred: true }).checks[c.name].now = c.to;
  else if (c.op === "push")
    for (const check of Object.values(s.checks)) check.now = "none";
  else if (c.op === "end") s.ended = true;
  else if (c.op === "label" || c.op === "unlabel")
    s.issues[c.issue].labelled = c.op === "label";
  else if (c.op === "close" || c.op === "reopen")
    s.issues[c.issue].open = c.op === "reopen";
}

export default test<Act, State, { world: typeof world }>({
  id: "sites",
  maxSteps: 14,
  hosts: { world },
  state: () => ({
    owed: { pr: [], thread: [] },
    checks: {
      unit: { now: "running", told: false },
      lint: { now: "running", told: false },
    },
    stirred: false,
    issues: {
      2: { labelled: false, open: true },
      3: { labelled: false, open: true },
    },
    matched: [],
    ended: false,
    over: false,
  }),
  choices(w): Choice<Act>[] {
    const found: Choice<Act>[] = [];
    const possible = changes(w.state, "t" + w.step);
    for (const what of w.state.about
      ? [w.state.about]
      : (["pr", "issues", "thread"] as const)) {
      for (const c of possible[what])
        found.push(choice<Act>(c, c.op === "end" ? 1 : 6));
      if (what === "pr" && w.state.over) continue;
      found.push(choice<Act>({ op: "poll", what }, 24));
      for (const at of [0, 1, 2, 3]) {
        for (const fault of ["500", "429", "drop"] as Fault[])
          found.push(choice<Act>({ op: "poll", what, at, fault }));
        for (const change of possible[what])
          found.push(choice<Act>({ op: "poll", what, at, change }));
      }
    }
    return found;
  },
  act(w, a) {
    w.state.about ??=
      a.op === "poll"
        ? a.what
        : "issue" in a
          ? "issues"
          : a.op === "reply" || a.op === "elsewhere"
            ? "thread"
            : "pr";
    w.hosts.world.send(a);
  },
  reply(w, sent, reply) {
    const s = w.state,
      a = sent.action as Act;
    if (a.op !== "poll") return note(s, a);
    const got = reply as Polled;
    // A change planned for a request that was never made did not happen.
    const during = a.change && got.changed ? a.change : undefined;
    if (during) note(s, during);
    if (!got.ok) return;
    // A thread cut short by a failure is told as far as it was read, so only an undisturbed poll must know everything.
    const clean = !during && !a.fault;

    if (a.what === "issues") {
      for (const e of got.events) {
        const n = e.summary.match(/#(\d+)/)![1];
        const joined = e.kind === "item.matched";
        assert(joined !== s.matched.includes(n), "issue-once", e.summary);
        s.matched = joined
          ? [...s.matched, n]
          : s.matched.filter((m) => m !== n);
      }
      const match = Object.entries(s.issues)
        .filter(([, i]) => i.labelled && i.open)
        .map(([n]) => n);
      if (clean) expect([...s.matched].sort(), "issues-told").toEqual(match);
      return;
    }

    for (const e of got.events.filter((e) =>
      ["review", "comment", "message"].includes(e.kind),
    )) {
      const text = e.body?.match(/t\d+$/)?.[0] ?? "";
      assert(
        s.owed[a.what].includes(text),
        "said-once",
        `${e.summary}: ${e.body}`,
      );
      s.owed[a.what] = s.owed[a.what].filter((t) => t !== text);
    }
    if (clean) expect(s.owed[a.what], "all-said").toEqual([]);
    if (a.what === "thread") return;

    const alarms = got.events.filter((e) => e.kind === "ci");
    assert(
      alarms.length <= 1 && (s.stirred || alarms.length === 0),
      "ci-once",
      JSON.stringify(alarms),
    );
    for (const [name, c] of Object.entries(s.checks)) {
      const named = alarms.some((e) => e.summary.includes(name));
      if (named) c.told = true;
      else if (got.fine.includes(name)) c.told = false;
      if (clean && c.now === "failure")
        assert(c.told, "ci-told", `${name} fails, and nobody was told`);
    }
    if (clean) s.stirred = false;
    if (clean) expect(got.done, "ended").toEqual(s.ended);
    s.over = got.done;
  },
});
