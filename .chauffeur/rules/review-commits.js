// .githooks/post-commit prints this once a commit exists, unless it only has Markdown.
const DUE = /review-due: [0-9a-f]{40}/;

export default {
  schema_version: 2,
  id: "review-commits",
  name: "Review each commit",
  on: "tool_result",
  when: { tools: ["shell", "execute"], session_kind: "top_level" },
  steps: [],
  then: {
    delivery: "steer",
    text: "Chauffeur: A commit is due for review; the output names it after `review-due:`. Follow `.chauffeur/reviews.md` in the worktree you committed in: launch its reviewers with the subagent tool, and the skeptic once they are done. A commit that only answers findings goes back once, and only to the reviewers whose findings it answers. Skip a commit that is already in review. Meanwhile, go on with work that does not touch the same files.",
  },
  admit(facts) {
    return DUE.test(facts.result);
  },
};
