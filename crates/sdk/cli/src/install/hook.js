// The plugin's own deadline is 60 s per handler; a hook waits a little longer.
const HOOK_DEADLINE_MS = 75_000;
// The largest verdict read.
const MAX_VERDICT = 32 * 1024 * 1024;

// Runs one hook of the plugin: `<plugin> --tack-hook <harness>` reads the
// event and writes the verdict. A hook that cannot be answered denies a tool
// hook's call and keeps an event hook's event.
function hook(name, payload, tool) {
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
    const proc = spawn(BIN, ["--tack-hook", HARNESS], {
      stdio: ["pipe", "pipe", "ignore"],
    });
    let out = "";
    const timer = setTimeout(() => {
      proc.kill();
      failed(`no verdict within ${HOOK_DEADLINE_MS / 1000}s`);
    }, HOOK_DEADLINE_MS);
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
    proc.stdin.end(JSON.stringify({ hook: name, payload }));
  });
}

// The plugin's entry for hook `name`, when it answers it.
function answers(name) {
  return HOOKS.find((entry) => entry.hook === name);
}

// Runs hook `name` as the plugin declared it: a tool outside its `.only`
// kinds never starts it, and an observed hook is started and not waited
// for, its verdict ignored.
async function ask(name, payload, tool) {
  const entry = answers(name);
  if (!entry) return { verdict: "allow" };
  if (entry.tools && !entry.tools.includes(payload.tool))
    return { verdict: "allow" };
  if (entry.observe) {
    hook(name, payload, tool);
    return { verdict: "allow" };
  }
  return hook(name, payload, tool);
}
