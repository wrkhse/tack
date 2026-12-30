// .githooks/pre-push prints this on the first push of a branch, unless it only has Markdown.
const DUE = /review-due: [0-9a-f]{40}/;

export default {
  schema_version: 2,
  id: "review-feature",
  name: "Review each feature once",
  on: "tool_result",
  when: { tools: ["shell", "execute"], session_kind: "top_level" },
  steps: [],
  then: {
    delivery: "steer",
    text: "Chauffeur: This branch is due for its one review; the output names its commit after `review-due:`. Unless it already had it, follow `.chauffeur/reviews.md` in that worktree before you open the pull request.",
  },
  admit(facts) {
    return DUE.test(facts.result);
  },
};
