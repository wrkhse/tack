# Bench

A design, not built. It is for one question: **does this plugin make a real agent better or worse?**

An author writes a few tasks with a check each. `tack bench` gives them to a real agent with the plugin off and on, and compares how often the
check passes, and the time, turns, tokens and cost. [Harbor](https://harborframework.com) runs each trial in a container of its own. Tack
writes Harbor's files, puts the plugin in, keeps to the cost limit and compares.

It is a command of `tack`, for authors. Nothing of it is in a plugin's program, and a plugin's repository needs only a built `tack`, Docker and
Harbor (`uv tool install harbor`).

## What you write

A folder for each task, in the plugin's own `bench` folder:

```text
bench/fix-failing-test/
  task.json
  repo/        the files the agent starts with
  hidden/      put over the agent's work before the check, so that it cannot be read or changed
  solution/    files that make the check pass, to prove that it can
  bin/         optional: stand-ins for programs such as `gh`, first on the PATH
  Dockerfile   optional: when the task needs more than Node, Python and git
```

```json
{
  "prompt": "The test in tests/date.test.js fails. Fix the code, not the test.",
  "check": ["node", "--test", "tests"],
  "timeout_seconds": 600
}
```

The check passes when it exits with 0. A field that Tack does not know is refused, as in a manifest. `tack build` has to skip `bench`, as it
skips `tests`.

## What you type

All output here is made up.

**`tack bench verify`** asks no model. Each check has to fail on the starting files and pass with the solution.

```text
fix-failing-test   fails at the start, passes with its solution
rename-in-files    PASSES AT THE START: the check proves nothing
```

**`tack bench run --agent claude --model anthropic/MODEL --rounds 3 --max-usd 20`** compares off with on. With `--dry-run` it only shows the plan:

```text
10 tasks x 3 rounds x 2 variants = 60 trials
about $11.40, from 6 earlier trials with this model; the limit is $20
```

Without earlier trials the cost is `unknown`, and only `--rounds 1` is allowed, which then gives the estimate.

**`tack bench report`** shows the last run again. `--json` is for agents and scripts.

```text
chauffeur in claude, 30 pairs, 1 not scored (the model's site failed)

            off       on        change   by chance
passed      21 of 29  27 of 29  +6       3 in 100    no clear difference
time        94 s      121 s     +29%     1 in 1000   SLOWER
turns       14        13        -7%      20 in 100   no clear difference
tokens      210k      214k      +2%      61 in 100   no clear difference
cost        $0.19     $0.20     +4%      48 in 100   no clear difference

These tasks only. "No clear difference" does not prove that there is none.
```

## Variants

| Variant        | What the agent has                           | Compared with |
| -------------- | -------------------------------------------- | ------------- |
| `off`          | No plugin                                    |               |
| `on`           | The plugin                                   | `off`         |
| `without:PATH` | The plugin, built without one file or folder | `on`          |
| `on-again`     | The same as `on`, to see the noise itself    | `on`          |

**A part is named by its path in the plugin's folder,** since in Tack the files are the parts: `without:tools/grep-recursive.lua` is one rule of
Chauffeur, and `without:write_file.tool.blood` one tool of `files`. Tack copies the folder, removes the path and builds the copy. The plugin
needs no switch for it, and no name has to be kept up to date.

A file that other files use cannot be left out: the copy does not build, and the compiler's message is shown before any trial starts.
Building without each of those two parts, and being refused without `rules.blood`, was tried.

## How a trial runs

1. **Build.** Tack makes the Linux program of each variant, with what `tack release` uses, for the container's processor only.
2. **Prepare.** It writes each task as a Harbor task, and one Harbor job for each task and round. A job holds one trial of every variant, and they run
   side by side, so a slow hour at the model's site hits all of them.
3. **Start.** Harbor makes a container with the starting files in a git repository, and its own agent class puts the agent in.
4. **Install.** A wrapper in place of the agent's program runs `PLUGIN install AGENT` with an empty `TACK_HOME`, writes down the time, and starts the
   agent. The variant `off` has the same wrapper without the install. Time counts from there, so installing is not in it.
5. **Work.** The agent gets the prompt, and has until the time limit.
6. **Check.** Harbor puts `hidden` over the work and runs the check.
7. **Keep.** Tack reads the result, tokens and cost from Harbor's `result.json`, and counts the agent's steps in `trajectory.json` as turns. The
   plugin's traces are kept beside them, so `logs` can show what it did.

A job that is finished is never run again. After a stop, the same command goes on with the rest, and removes containers of a job that was cut off.

## How it is judged

**Trials are compared in pairs:** the same task in the same round, with one variant and with the other. Long and short tasks then do not blur
the result. Time, turns, tokens and cost are compared as ratios, only where both trials of a pair passed, since giving up early is not being fast.

**What counts as noise:** if two variants were the same, each pair could as well have come out the other way round. Tack swaps the pairs at random
many times and counts how often the difference gets as large as the real one. **Only when that is less than 1 in 100 is it a difference.**
Comparing several variants shares that limit: with four comparisons it is 1 in 400.

- Fewer than 8 pairs can never get below 1 in 100. The report then says `too few to tell`.
- A trial is **not scored** when the plugin could not be installed, the agent did not start, or the model's site failed. Its pair is left
  out, and counted in the report. A time-out is scored, as the check finds it.
- **Small differences need many trials.** In a simulation with made-up but plausible noise:

| Trials for each variant | 15% slower is found | 30% slower is found | Same plugin called different in any measure |
| ----------------------- | ------------------- | ------------------- | ------------------------------------------- |
| 10 tasks x 3 rounds     | 12%                 | 54%                 | 4%                                          |
| 15 tasks x 3 rounds     | 20%                 | 82%                 | 2%                                          |
| 10 tasks x 6 rounds     | 34%                 | 96%                 | 3%                                          |

The rule in Chauffeur's own bench called the same plugin different in 12 to 17% of these, and in 27% with 5 pairs.

## Safety

- **`--max-usd` is required.** Harbor has no limit for a whole run, so Tack has one: before each job it adds the dearest job so far to what is spent,
  and stops if that passes the limit. A job that is running is not cut off, so the last one can go over.
- **A cost that is not known stops the run,** unless `--prices IN,OUT,CACHED` gives dollars per million tokens. Three trials in a row that are not
  scored stop it too.
- **The cost is the agent's model only.** What a plugin's own `tack.Model` asks is not in it. The report gives the number of questions, from the traces.
- **With a subscription the cost is what the tokens would cost,** not a bill.
- **Nothing of yours is in the container:** not your home, `~/.tack`, or settings. A plugin that needs a token or an access list gets it from
  `--home FOLDER`, which is copied to `TACK_HOME`. Use keys made for this, with a low limit.
- **Keys come from the environment,** never from `task.json` or a command line. The agent and the task's code can read the model's key, as
  they can on your machine.
- **Tasks run code, and an agent runs more.** It stays in the container, with network, since the agent needs its model. Run only tasks you have read.
  Harbor can limit the network to named sites. That is for later.

## Agents

Tried with Harbor 0.28.0 in Linux arm64 containers, with a scripted stand-in for the model and no account. Chauffeur was installed in each, and its
rule refused the agent's command, so the check failed with `on` and passed with `off`.

| Agent       | Plugin works | Tokens | Cost                         | Turns | Sign-in Harbor takes (read in its code, not tried) |
| ----------- | ------------ | ------ | ---------------------------- | ----- | -------------------------------------------------- |
| Claude Code | yes          | yes    | its own estimate             | yes   | API key, or `CLAUDE_CODE_OAUTH_TOKEN`              |
| OpenCode 2  | yes          | yes    | yes                          | yes   | The provider's API key                             |
| Codex       | yes          | yes    | from Harbor's list of prices | yes   | API key, or a file in `CODEX_AUTH_JSON_PATH`       |
| Pi          | yes          | yes    | none here; needs `--prices`  | yes   | API key, or `ANTHROPIC_OAUTH_TOKEN`                |

One small Python file serves all four: 56 lines in the trial, with the stand-in for the model. It extends Harbor's classes, which can change, so Tack
names the Harbor version it works with and refuses others. Codex and Pi only worked when the Harbor task named a user for the agent.

**What else the trials showed,** on one small task:

- The same plugin twice, with 10 pairs, came out at 19, 9 and 2 in 100 for time. So 1 in 100 was right three times, and 5 in 100 wrong once.
- A rule that added about a second to each call was found, at 2 in 1000. One that added 60 ms was not.
- Codex took about 12 seconds with the plugin's install in it, and 8 without, so the time has to start after it.
- Stopping Harbor left a container running. Its own `resume` kept the 4 finished trials and ran the rest.
- The key was masked in Harbor's files, and was in no other file of the run.

**Not tried:** a real model, x86_64, a Linux machine as the author's, Harbor downloading the agents itself (the image had them), a plugin with background
work such as Sourcefed, and Chauffeur's tasks in this form.

## Why not another way

| Way                                | Why not                                                                                                                                                                              |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Tack's own runner, on your machine | It needs no Docker or Python. But agents would run unwatched beside your files, and Tack would read tokens and cost from four agents' own formats: about 550 more lines, an estimate |
| The bench stays in Chauffeur       | It serves one plugin in one agent, OpenCode, with over 6,000 lines of Rust. Sourcefed would need its own                                                                             |
| Harbor without `tack bench`        | It does not build variants, pair trials, say what is noise, or stop a run at a cost                                                                                                  |
| `replay`                           | It shows for free what a plugin answers to recorded calls, but not what the agent does next                                                                                          |

The price of Harbor is 371 MB of Python packages, Docker, and a version to follow. Only authors pay it.

**No shared piece with the tests in real agents.** `lib/tests/agents.py` checks exact answers in scratch homes, and the bench compares many runs in
containers, so sharing saves no code. The bench's own tests do use its scripted model, `lib/tests/fixtures/model.mjs`.

## What is left out

- Stand-ins for MCP servers, and files outside the project. 19 of the 22 tasks in Chauffeur's repository have neither.
- Chauffeur's probe of each request, and its report on each judge.
- Comparing agents, models or versions of a plugin; a web page; Harbor's cloud.

## Size

About 780 lines of Blood in `cli/bench`, and none in `lib`: reading tasks 110, Harbor's files 150, variants 110, running with the cost limit 180,
comparing 120, the report 110. Then 60 lines of Python for Harbor, and 250 for tests. These are estimates.

## Building it

Each step is a commit that works by itself, and is reviewed.

1. **`verify`.** Proved with a good task, one that passes at the start, and one whose solution fails.
2. **`run` with off and on, in Claude Code,** with the cost limit and plain results. Proved with the scripted model: a rule that refuses changes the
   result, a stopped run goes on and leaves no container, and a run stops at its limit.
3. **The comparison.** Proved with `on-again`, which shows no difference, and a slowed rule, which does.
4. **OpenCode, Codex and Pi.** Proved with the same tests in each.
5. **`without:PATH`.** Proved by leaving out the rule that refuses, and a file that others need.
6. **Chauffeur's first report,** from its own repository with a real model, once you agree to the cost.

## To decide

- **Harbor, or a runner of our own?** Harbor, for its containers and for the tokens and cost of four agents.
- **May `tack` hold a Python file?** Yes, 60 lines that it writes out for Harbor. Harbor's agents take a plugin in no other way that was found.
- **1 in 100, or 5 in 100?** 1 in 100. It misses more small differences, but a false one sends an author after nothing.
- **Is `--max-usd` always required?** Yes. A default would be a guess about your money.
- **Is a part a file?** Yes. Switches inside a plugin could be finer, but every author would have to write them.
- **Which model and limit for the first report?** The model you work with most, one round and $5, then more from what that cost.
- **Do Chauffeur's tasks move here?** No, they stay with Chauffeur. Tack has one small task for its tests.
