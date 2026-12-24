// Each hook waits HOOKS' deadline_ms: its handler's limit and a little more.
// The largest verdict read.
const MAX_VERDICT = 32 * 1024 * 1024;

// Hooks still running, observed ones included: the session waits for them
// as it ends, each bounded by its deadline.
const inFlight = new Set();

function settled() {
  return Promise.allSettled([...inFlight]);
}

// Runs one hook of the plugin and tracks it until it settles.
function hook(cwd, name, payload, tool, call) {
  const run = runHook(cwd, name, payload, tool, call);
  inFlight.add(run);
  run.finally(() => inFlight.delete(run));
  return run;
}

// Runs one hook of the plugin in `cwd`: `<plugin> --tack-hook <harness>` reads the
// event and writes the verdict. A hook that cannot be answered denies a tool
// hook's call and keeps an event hook's event.
function runHook(cwd, name, payload, tool, call) {
  return new Promise((resolve) => {
    const failed = (why) =>
      resolve(
        tool
          ? {
              verdict: "deny",
              reason: `${PLUGIN}: hook ${name} failed: ${why}`,
            }
          : { verdict: "allow" },
      );
    // In its own process group: a harness that stops its children as it
    // exits does not stop a hook still answering the turn's last events.
    const proc = spawn(BIN, ["--tack-hook", HARNESS], {
      cwd,
      stdio: ["pipe", "pipe", "ignore"],
      detached: true,
    });
    let out = "";
    const deadline = answers(name).deadline_ms;
    const timer = setTimeout(() => {
      proc.kill();
      failed(`no verdict within ${deadline / 1000}s`);
    }, deadline);
    proc.stdout.setEncoding("utf8");
    proc.stdout.on("data", (chunk) => {
      out += chunk;
      if (out.length > MAX_VERDICT) proc.kill();
    });
    proc.on("error", (error) => {
      clearTimeout(timer);
      failed(error.message);
    });
    proc.on("close", (code) => {
      clearTimeout(timer);
      try {
        resolve(JSON.parse(out));
      } catch {
        failed(`exited (${code}) without a verdict`);
      }
    });
    proc.stdin.on("error", () => {});
    proc.stdin.end(JSON.stringify({ hook: name, payload, call }));
  });
}

// The plugin's entry for hook `name`, when it answers it.
function answers(name) {
  return HOOKS.find((entry) => entry.hook === name);
}

// The session's `ask`, whose hooks run in its project folder `cwd`.
function asker(cwd) {
  return (...event) => askIn(cwd, ...event);
}

// Runs hook `name` as the plugin declared it: a tool outside its `.only`
// kinds never starts it, and an observed hook is started and not waited
// for, its verdict ignored. `call` holds the harness's ids of a tool call.
async function askIn(cwd, name, payload, tool, call) {
  const entry = answers(name);
  if (!entry) return { verdict: "allow" };
  if (entry.tools && !entry.tools.includes(payload.tool))
    return { verdict: "allow" };
  if (entry.observe) {
    hook(cwd, name, payload, tool, call);
    return { verdict: "allow" };
  }
  return hook(cwd, name, payload, tool, call);
}
