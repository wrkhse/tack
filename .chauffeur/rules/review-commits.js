// A commit that landed gets reviewed. Code decides; the judge is not asked.
// `git commit -q` prints nothing itself, so the hook's last line counts too.
const COMMIT = /\bgit\b[^\n;&|]*\bcommit\b/;
const LANDED =
  /^\s*\[[^\]\n]+ [0-9a-f]{7,40}\] |pre-commit: all checks passed/m;

export default {
  schema_version: 2,
  id: "review-commits",
  name: "Review each commit",
  on: "tool_result",
  when: { tools: ["shell", "execute"], session_kind: "top_level" },
  steps: [],
  then: {
    delivery: "steer",
    text: "Chauffeur: That commit needs its reviews. Read `.chauffeur/reviews.md` in the worktree you committed in, and launch the reviewers it names with the subagent tool, all at once, each with the commit's full hash. A commit that only answers findings goes back once, and only to the reviewers whose findings it answers. Skip this for a commit without code, tests or build files, or one that is already in review. Go on with work that does not touch the same files meanwhile.",
  },
  cooldown_seconds: 1,
  admit(facts) {
    return COMMIT.test(facts.input) && LANDED.test(facts.result);
  },
};
