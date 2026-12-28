// Deliveries that emulate signs as GitHub does, to our own listener. The watches poll once an hour, so what is told soon
// came by webhook. Its release has no Slack deliveries yet; those are in watch.py.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { freePort, program, REPO, Sites } from "./sites";

const port = freePort();
const sites = await Sites.start();

function sourcefed(...args: string[]) {
  const got = Bun.spawnSync([program, ...args], {
    cwd: sites.home,
    env: sites.env,
  });
  if (got.exitCode) throw new Error(`${args.join(" ")}: ${got.stderr}`);
  return got.stdout.toString();
}

async function until(what: string, done: () => boolean | Promise<boolean>) {
  const end = Date.now() + 30_000;
  while (!(await done())) {
    if (Date.now() > end)
      throw new Error(
        `no ${what}\n${sourcefed("watching")}\n${sourcefed("events")}`,
      );
    await Bun.sleep(200);
  }
}

try {
  await sites.reset();
  writeFileSync(join(sites.home, "tack/tokens/github-webhook"), "a-secret\n");
  sourcefed("webhooks", "--port", String(port));
  await until("listener", () =>
    fetch(`http://127.0.0.1:${port}/`).then(
      () => true,
      () => false,
    ),
  );

  await sites.gh("POST", `${REPO}/hooks`, {
    events: ["*"],
    config: {
      url: `http://127.0.0.1:${port}/github`,
      content_type: "json",
      secret: "a-secret",
    },
  });

  const watches = {
    pr: ["github", { repo: "ann/app", prNumber: 1, every: 3600 }],
    issues: [
      "github-issues",
      { repo: "ann/app", labels: ["bug"], every: 3600 },
    ],
  } as const;
  for (const [name, [source, input]] of Object.entries(watches))
    sourcefed(
      "watch",
      "--name",
      name,
      "--source",
      source,
      "--input",
      JSON.stringify(input),
    );
  // The first poll only learns what is there already.
  await Bun.sleep(5000);

  await sites.change({ op: "comment", text: "t1" });
  await sites.change({ op: "label", issue: 2 });
  for (const name of Object.keys(watches))
    await until(`event for ${name}`, () =>
      sourcefed("events")
        .split("\n")
        .some((line) => line.startsWith(`${name} `)),
    );
  console.log(
    "ok a comment and a label each arrive by a webhook that emulate signed",
  );
} finally {
  Bun.spawnSync(["pkill", "-f", `^${program} (daemon|work)`]);
  sites.stop();
}
process.exit(0);
