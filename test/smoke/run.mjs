// Smoke test for one release tarball, run on that target's CI runner. It
// unpacks into a throwaway HOME, checks the version, builds a plugin with the
// packaged tack, and has the built plugin answer one hook: a write into
// protected/ is denied. Every step has a deadline; the folder is removed.
//
// Usage: node test/smoke/run.mjs <tarball> <version> <plugin dir>

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const STEP_MS = 600_000;
const BINARIES = ["tack", "tack-daemon", "tack-exec"];

const [, , tarballArg, expectedVersion, pluginArg] = process.argv;
if (!tarballArg || !expectedVersion || !pluginArg)
  throw new Error("usage: run.mjs <tarball> <version> <plugin dir>");

const home = mkdtempSync(path.join(tmpdir(), "tack-smoke-"));
const bin = path.join(home, "bin");
const env = {
  PATH: process.env.PATH ?? "",
  HOME: home,
  XDG_CONFIG_HOME: path.join(home, "config"),
  XDG_STATE_HOME: path.join(home, "state"),
};
// The build runs cargo, whose toolchain lives under the real HOME.
const realHome = process.env.HOME ?? "";
env.CARGO_HOME = process.env.CARGO_HOME ?? path.join(realHome, ".cargo");
env.RUSTUP_HOME = process.env.RUSTUP_HOME ?? path.join(realHome, ".rustup");
if (process.env.CARGO) env.CARGO = process.env.CARGO;

function run(command, args, input) {
  const result = spawnSync(command, args, {
    env,
    input,
    encoding: "utf8",
    timeout: STEP_MS,
  });
  if (result.error || result.status !== 0) {
    throw new Error(
      command +
        " " +
        args.join(" ") +
        ": " +
        (result.error?.message ?? "exit " + result.status) +
        "\n" +
        result.stdout +
        result.stderr,
    );
  }
  return result.stdout;
}

try {
  mkdirSync(bin);
  run("tar", ["-xzf", path.resolve(tarballArg), "-C", bin]);
  for (const name of BINARIES) {
    if (!existsSync(path.join(bin, name)))
      throw new Error("the tarball has no " + name);
  }
  console.log("PASS the tarball holds " + BINARIES.join(", "));

  const version = run(path.join(bin, "tack"), ["--version"]).trim();
  if (version !== "tack " + expectedVersion)
    throw new Error("tack --version is " + version);
  console.log("PASS " + version);

  const dist = path.join(home, "dist");
  const built = run(path.join(bin, "tack"), [
    "build",
    path.resolve(pluginArg),
    "--target",
    "mcp",
    "--out",
    dist,
  ]);
  const plugin = built
    .split("\n")
    .find((line) => line && !line.endsWith("tack-exec"));
  console.log("PASS tack build wrote " + built.trim().split("\n").join(", "));

  const event = JSON.stringify({
    hook_event_name: "PreToolUse",
    tool_name: "Write",
    tool_input: { file_path: "/w/protected/a.md", content: "hi" },
  });
  const answer = JSON.parse(
    run(plugin, ["--tack-hook", "claude", "ToolBefore"], event),
  );
  if (answer?.hookSpecificOutput?.permissionDecision !== "deny")
    throw new Error(
      "the protected write was not denied: " + JSON.stringify(answer),
    );
  console.log("PASS the built plugin denied a protected/ write");
} finally {
  rmSync(home, { recursive: true, force: true });
}
