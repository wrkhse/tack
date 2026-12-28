// GitHub and Slack as emulate plays them, behind a proxy that can fail a request or let something happen before it.
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createEmulator, type Emulator } from "emulate";

export type Change =
  | { op: "review" | "line" | "comment" | "reply" | "elsewhere"; text: string }
  | { op: "check"; name: string; to: "failure" | "success" | "running" }
  | { op: "label" | "unlabel" | "close" | "reopen"; issue: number }
  | { op: "push" | "end" };
export type Fault = "500" | "429" | "drop";
export type Poll = {
  op: "poll";
  what: "pr" | "issues" | "thread";
  at?: number;
  fault?: Fault;
  change?: Change;
};
export type Event = { kind: string; summary: string; body?: string };
/** `changed` is whether the change was made, and `fine` the checks that GitHub showed as not failing. */
export type Polled = {
  ok: boolean;
  events: Event[];
  done: boolean;
  changed: boolean;
  fine: string[];
};

// emulate allows a token 5,000 requests, as GitHub does in an hour, so each trial takes the next one.
const TOKENS = Array.from({ length: 200 }, (_, n) => `token-${n}`);
export const REPO = "/repos/ann/app";
const CHECKS = ["unit", "lint"];
export const program = join(
  resolve(process.env.OUT ?? "../../../../out"),
  "sourcefed",
);

export function freePort() {
  const taken = Bun.serve({ port: 0, fetch: () => new Response() });
  const port = taken.port!;
  taken.stop(true);
  return port;
}

const proxied = (port: number, site: string) =>
  `http://127.0.0.1:${port}/${site}`;

export class Sites {
  home = mkdtempSync(join(tmpdir(), "sourcefed-"));
  env = {
    HOME: this.home,
    TACK_HOME: join(this.home, "tack"),
    XDG_CONFIG_HOME: join(this.home, "config"),
    PATH: process.env.PATH,
  };
  trials = 0;
  pushes = 0;
  token = "";
  cursors: Record<string, unknown> = {};
  head = "";
  checks: Record<string, number> = {};
  thread = { channel: "", ts: "" };
  poll?: Poll;
  asked = 0;
  changed = false;
  fine: string[] = [];

  static async start() {
    const [proxy, githubPort, slackPort] = [freePort(), freePort(), freePort()];
    const github = await createEmulator({
      service: "github",
      port: githubPort,
      baseUrl: proxied(proxy, "github"),
      seed: {
        tokens: Object.fromEntries(
          TOKENS.map((t) => [t, { login: "ann", scopes: ["repo"] }]),
        ),
        github: {
          users: [{ login: "ann" }],
          repos: [{ owner: "ann", name: "app", auto_init: true }],
        },
      },
    });
    const slack = await createEmulator({
      service: "slack",
      port: slackPort,
      seed: {
        tokens: Object.fromEntries(
          TOKENS.map((t) => [
            t,
            {
              login: "U000000001",
              scopes: ["chat:write", "channels:history", "users:read"],
            },
          ]),
        ),
        slack: { channels: [{ name: "general" }] },
      },
    });
    return new Sites(github, slack, {
      proxy,
      github: `http://127.0.0.1:${githubPort}`,
      slack: `http://127.0.0.1:${slackPort}`,
    });
  }

  private constructor(
    private github: Emulator,
    private slack: Emulator,
    private at: { proxy: number; github: string; slack: string },
  ) {
    Bun.serve({
      port: at.proxy,
      hostname: "127.0.0.1",
      fetch: (r) => this.answer(r),
    }).unref();
    for (const dir of [
      "config/sourcefed/sources",
      "tack/tokens",
      "tack/access",
    ])
      mkdirSync(join(this.home, dir), { recursive: true });
    // Only the proxy may be reached, so nothing here can ask the real sites, whatever goes wrong.
    writeFileSync(
      join(this.home, "tack/access/sourcefed.json"),
      JSON.stringify({
        sites: { [`127.0.0.1:${at.proxy}`]: { token: "site" } },
      }),
    );
    // Our own sources, with the proxy's address instead of the site's.
    for (const kind of ["github", "github-issues", "slack"]) {
      const text = readFileSync(
        join(import.meta.dir, `../../sources/${kind}.lua`),
        "utf8",
      );
      writeFileSync(
        join(this.home, `config/sourcefed/sources/${kind}.lua`),
        `GITHUB = "${proxied(at.proxy, "github")}"\n${text.replace("https://slack.com", proxied(at.proxy, "slack"))}`,
      );
    }
  }

  /** The same start for each trial: a pull request with two checks, two issues, and a thread. */
  async reset() {
    this.github.reset();
    this.slack.reset();
    this.cursors = {};
    this.pushes = 0;
    this.token = TOKENS[this.trials++ % TOKENS.length];
    writeFileSync(join(this.home, "tack/tokens/site"), this.token + "\n");
    const main = await this.gh("GET", `${REPO}/git/ref/heads/main`);
    await this.gh("POST", `${REPO}/git/refs`, {
      ref: "refs/heads/work",
      sha: main.object.sha,
    });
    await this.push();
    await this.gh("POST", `${REPO}/pulls`, {
      title: "One",
      head: "work",
      base: "main",
    });
    for (const name of CHECKS) await this.check(name, "running");
    for (const title of ["Two", "Three"])
      await this.gh("POST", `${REPO}/issues`, { title });
    const channel = (await this.sl("conversations.list", {})).channels[0].id;
    this.thread = {
      channel,
      ts: (await this.sl("chat.postMessage", { channel, text: "root" })).ts,
    };
    for (const what of ["pr", "issues", "thread"] as const)
      await this.run({ op: "poll", what });
  }

  async gh(method: string, path: string, body?: unknown) {
    const reply = await fetch(this.at.github + path, {
      method,
      headers: {
        authorization: `Bearer ${this.token}`,
        "content-type": "application/json",
      },
      body: body && JSON.stringify(body),
    });
    if (!reply.ok)
      throw new Error(
        `${method} ${path}: ${reply.status} ${await reply.text()}`,
      );
    return reply.json();
  }

  async sl(method: string, body: Record<string, string>) {
    const reply = await (
      await fetch(`${this.at.slack}/api/${method}`, {
        method: "POST",
        headers: { authorization: `Bearer ${this.token}` },
        body: new URLSearchParams(body),
      })
    ).json();
    if (!reply.ok) throw new Error(`${method}: ${reply.error}`);
    return reply;
  }

  /** A new commit, which has no checks yet. */
  private async push() {
    const file = `file-${this.pushes++}.txt`;
    this.head = (
      await this.gh("PUT", `${REPO}/contents/${file}`, {
        message: file,
        content: "YQ==",
        branch: "work",
      })
    ).commit.sha;
    this.checks = {};
  }

  private async check(name: string, to: string) {
    const now =
      to === "running"
        ? { status: "in_progress" }
        : { status: "completed", conclusion: to };
    if (this.checks[name])
      return this.gh("PATCH", `${REPO}/check-runs/${this.checks[name]}`, now);
    this.checks[name] = (
      await this.gh("POST", `${REPO}/check-runs`, {
        name,
        head_sha: this.head,
        ...now,
      })
    ).id;
  }

  async change(c: Change): Promise<unknown> {
    if (c.op === "review")
      return this.gh("POST", `${REPO}/pulls/1/reviews`, {
        event: "COMMENT",
        body: c.text,
      });
    if (c.op === "line")
      return this.gh("POST", `${REPO}/pulls/1/comments`, {
        body: c.text,
        path: "a.txt",
        line: 1,
      });
    if (c.op === "comment")
      return this.gh("POST", `${REPO}/issues/1/comments`, { body: c.text });
    if (c.op === "reply")
      return this.sl("chat.postMessage", {
        channel: this.thread.channel,
        thread_ts: this.thread.ts,
        text: c.text,
      });
    if (c.op === "elsewhere")
      return this.sl("chat.postMessage", {
        channel: this.thread.channel,
        text: c.text,
      });
    if (c.op === "check") return this.check(c.name, c.to);
    if (c.op === "push") return this.push();
    if (c.op === "end")
      return this.gh("PATCH", `${REPO}/pulls/1`, { state: "closed" });
    if (c.op === "label")
      return this.gh("POST", `${REPO}/issues/${c.issue}/labels`, {
        labels: ["bug"],
      });
    if (c.op === "unlabel")
      return this.gh("DELETE", `${REPO}/issues/${c.issue}/labels/bug`);
    return this.gh("PATCH", `${REPO}/issues/${c.issue}`, {
      state: c.op === "close" ? "closed" : "open",
    });
  }

  /** One poll with the real program and the real curl. What it found counts only when it ends well, as in the daemon. */
  async run(poll: Poll): Promise<Polled> {
    Object.assign(this, { poll, asked: 0, changed: false, fine: [] });
    rmSync(join(this.home, "tack/shared"), { recursive: true, force: true });
    const [source, input] = {
      pr: ["github", { repo: "ann/app", prNumber: 1 }],
      issues: ["github-issues", { repo: "ann/app", labels: ["bug"] }],
      thread: [
        "slack",
        { channelId: this.thread.channel, threadTs: this.thread.ts },
      ],
    }[poll.what] as [string, object];
    const args = JSON.stringify({
      source,
      input: JSON.stringify(input),
      state: JSON.stringify(this.cursors[poll.what] ?? {}),
    });
    const child = Bun.spawn([program, "call"], {
      stdin: new Blob([JSON.stringify({ tool: "try_source", args })]),
      stdout: "pipe",
      stderr: "pipe",
      cwd: this.home,
      env: this.env,
    });
    const said = await new Response(child.stdout).text();
    this.poll = undefined;
    const text = said && JSON.parse(said).Text?.["0"];
    if (!text && !poll.fault)
      throw new Error(
        `a poll failed by itself: ${said}${await new Response(child.stderr).text()}`,
      );
    const got = text ? JSON.parse(text) : {};
    if (!text || got.got.why)
      return {
        ok: false,
        events: [],
        done: false,
        changed: this.changed,
        fine: this.fine,
      };
    this.cursors[poll.what] = got.state;
    const list: Event[] = Array.isArray(got.events) ? got.events : [];
    return {
      ok: true,
      events: list.map(({ kind, summary, body }) => ({ kind, summary, body })),
      done: !!got.got.done,
      changed: this.changed,
      fine: this.fine,
    };
  }

  private async answer(request: Request): Promise<Response> {
    const poll = this.poll;
    if (poll && this.asked++ === poll.at) {
      if (poll.change) {
        await this.change(poll.change);
        this.changed = true;
      }
      if (poll.fault === "500") return new Response("down", { status: 500 });
      if (poll.fault === "429")
        return new Response("{}", {
          status: 429,
          headers: { "retry-after": "30" },
        });
      // Half an answer, and then nothing.
      if (poll.fault === "drop")
        return new Response("[{", { headers: { "content-length": "500" } });
    }
    const url = new URL(request.url);
    const [, site, ...rest] = url.pathname.split("/");
    if (site === "github" && rest[0] === "graphql")
      return Response.json({
        data: await this.pullRequest((await request.json()).variables),
      });
    const headers = new Headers(request.headers);
    for (const name of ["host", "accept-encoding", "content-length"])
      headers.delete(name);
    const body = request.method === "GET" ? undefined : await request.text();
    const reply = await fetch(
      `${this.at[site as "github" | "slack"]}/${rest.join("/")}${url.search}`,
      { method: request.method, headers, body },
    );
    let text = await reply.text();
    if (rest.at(-1) === "conversations.replies" && reply.ok) {
      // emulate gives a thread whole; Slack gives pages, here of two.
      const said = JSON.parse(text),
        from = Number(new URLSearchParams(body).get("cursor") ?? 0);
      const more = said.messages?.length > from + 2;
      if (said.ok)
        text = JSON.stringify({
          ...said,
          messages: said.messages.slice(from, from + 2),
          has_more: more,
          response_metadata: { next_cursor: more ? String(from + 2) : "" },
        });
    }
    const kept = new Headers({
      "content-type": "application/json",
      etag: `"${Bun.hash(text)}"`,
    });
    if (reply.headers.has("link")) kept.set("link", reply.headers.get("link")!);
    if (request.headers.get("if-none-match") === kept.get("etag"))
      return new Response(null, { status: 304, headers: kept });
    return new Response(text, { status: reply.status, headers: kept });
  }

  /** emulate has no GraphQL for GitHub, so this answers our one query from what its REST side holds. */
  private async pullRequest(asked: {
    reviewsAfter?: string;
    contextsAfter?: string;
  }) {
    const pr = await this.gh("GET", `${REPO}/pulls/1`);
    const reviews = await this.gh(
      "GET",
      `${REPO}/pulls/1/reviews?per_page=100`,
    );
    const checks = (
      await this.gh("GET", `${REPO}/commits/${this.head}/check-runs`)
    ).check_runs;
    const page = (all: any[], after: string | undefined, size: number) => {
      const end = Number(after ?? 0) + size;
      return {
        nodes: all.slice(end - size, end),
        pageInfo: { hasNextPage: end < all.length, endCursor: String(end) },
      };
    };
    const shown = page(
      checks.map((c: any) => ({
        name: c.name,
        conclusion: c.conclusion?.toUpperCase() ?? null,
        detailsUrl: c.details_url,
      })),
      asked.contextsAfter,
      1,
    );
    this.fine.push(
      ...shown.nodes
        .filter((c) => c.conclusion !== "FAILURE")
        .map((c) => c.name),
      ...CHECKS.filter((name) => !checks.some((c: any) => c.name === name)),
    );
    return {
      repository: {
        pullRequest: {
          title: pr.title,
          state: pr.merged ? "MERGED" : pr.state.toUpperCase(),
          mergeable: "MERGEABLE",
          mergeStateStatus: "CLEAN",
          reviews: page(
            reviews.map((r: any) => ({
              databaseId: r.id,
              author: { login: r.user.login },
              state: r.state,
              submittedAt: r.submitted_at,
              body: r.body,
            })),
            asked.reviewsAfter,
            2,
          ),
          statusCheckRollup: { contexts: shown },
        },
      },
    };
  }

  stop() {
    rmSync(this.home, { recursive: true, force: true });
  }
}
