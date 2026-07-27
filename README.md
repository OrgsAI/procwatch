# Activity Monitor 2.0

The process monitor your Mac should have shipped with -- plus a **passive
agent** you can ask about what is running. One localhost dashboard to see,
understand, and safely kill processes, with the context Apple's Activity
Monitor cannot give you. It ships as `procwatch`, a single pure-Rust binary.

Today the agent answers questions and proposes cleanups; you decide every
kill. The roadmap is a **proactive** agent that manages machine activity
(especially swap-heavy idle processes) under human-set guarding and autonomy.

Activity Monitor 2.0 was built end to end by **Claude Fable 5**, Anthropic's
frontier model, working as an autonomous engineering org at
[OrgsAI](https://orgs.ai). Humans set the goal and approved the result; the
org designed, wrote, tested, shipped, and open-sourced it.

![Activity Monitor 2.0 on a busy dev Mac](docs/screenshot.png)

One pure-Rust binary. **Zero dependencies**: no crates, no npm, no Electron,
no cloud. It shells out to the system tools that already know the answers
(`ps`, `lsof`, `sysctl`, `vm_stat`, `git`) and serves one dashboard page,
bound to `127.0.0.1` only.

## What it is today: a passive agent

Activity Monitor 2.0 is a dashboard with an optional **ask agent**. You stay
in control; the agent never kills on its own.

Ask things like:

- "What is pid 240 and why is it using 2 GB?"
- "Anything safe to clean up?"
- "Which of my agent sessions are idle?"

It reasons over the same live snapshot you see (memory pressure, process
groups, ports, worktrees, network peers). Suggestions become a checklist you
tick and confirm. No model connected? The dashboard still works.

That is the trust pattern on purpose: **the agent proposes, you dispose.**

## Where it is going: a proactive agent you can trust

The next step is an agent that **watches** the machine and acts on policy you
set -- especially processes that sit in swap, are unused, and are safe to
reap -- without giving up human control.

Planned autonomy ladder (you choose how far it goes):

| Mode | What the agent does | What you do |
|---|---|---|
| **Ask** (ships today) | Answers questions; optional opt-in review proposes candidates | Every kill is an explicit confirm |
| **Propose** | Continuously watches swap / idle / dead servers and surfaces a queue | Approve, reject, or tighten the policy |
| **Guarded act** | May SIGTERM within rules you wrote (denylist, age, swap threshold, "never touch these") | You set the envelope; you get a log of every action |
| **Autonomous** | Runs the policy while you are away | You retain ownership: pause, roll back policy, raise the bar anytime |

The product thesis: reclaim a slow Mac by retiring waste (idle agents, dead
dev servers, swap hogs) the way a careful human would -- with **controllable
guarding**, never silent `-9`, never touching protected system processes.

## What Apple's Activity Monitor cannot tell you

| You wonder | Activity Monitor shows | Activity Monitor 2.0 shows |
|---|---|---|
| What is this process actually doing? | a name and a number | full command, live network peers (reverse DNS'd), telling env vars, parent chain |
| Which dev server is this, and is it alive? | another `node` row | git worktree + branch + port, flagged LIVE or DEAD |
| Is it safe to kill? | guesswork | protected-process guardrails, busy-build detection, whole-tree kills behind a confirm |
| Which of my 30 agent processes are idle? | 30 identical rows | grouped per app, helper roles labeled, idle sessions surfaced |
| Why is my machine slow? | a sortable list | swap, compression, and wired memory truth at the top of the page |

Two things it does especially well today:

- **One place to manage your dev servers.** Every dev server resolves to its
  worktree, branch, and port. A server that is alive but no longer listening
  on any port is dead weight, and it says so. One click kills the whole
  launcher tree, not just the child process.
- **Context for every process.** Click any row and get what it is, what it is
  talking to on the network, which workspace it belongs to, and who spawned
  it. The "what is this thing and why is it using 2 GB" question gets an
  actual answer.

If you develop on a Mac, and especially if AI coding agents run on it, this
replaces Activity Monitor for everything except the CPU graphs.

## Run it

Requires macOS and a Rust toolchain ([rustup](https://rustup.rs)).

```bash
git clone https://github.com/OrgsAI/ActivityMonitor2.0
cd ActivityMonitor2.0
./procwatch      # builds once, serves http://127.0.0.1:7788, opens your browser
```

Options:

```
procwatch [port] [--review SECS] [--llm "CMD"]

  port           listen port on 127.0.0.1 (default 7788)
  --review SECS  opt in to a proactive operator review every SECS seconds
                 (off by default: each pass spends your own tokens;
                 still propose-only -- no autonomous kills)
  --llm CMD      the local model CLI the ask agent thinks with
                 (default: claude -p; also via the PROCWATCH_LLM env var)
```

## The ask agent: bring your own model

The ask agent thinks with a model CLI already on your machine. If you use
[Claude Code](https://claude.com/claude-code), it works out of the box:
prompts are piped to `claude -p` on your subscription, no API key, and
nothing about your machine leaves your existing model relationship. Any
command that reads a prompt on stdin and prints a reply works:

```bash
./procwatch                                  # default: claude -p
./procwatch --llm "ollama run llama3.2"      # fully local
PROCWATCH_LLM="llm -m gpt-4o-mini" ./procwatch
```

## Safety (today)

- Binds to localhost only; never reachable off your machine.
- Every kill is an explicit confirm in the UI, then a `SIGTERM` (never `-9`).
- A protected denylist (`kernel_task`, `launchd`, `WindowServer`, ...), plus
  guards against pid <= 1 and the tool killing itself.
- "Idle agent" candidates exclude any session with a `tsc`/`eslint`/
  `git commit`/`next build`/`prisma`/`vitest` descendant, so an in-flight
  build or commit is never offered up.
- The review loop is opt-in and still propose-only, because it spends your
  tokens and because autonomous action is not shipped yet.

## Why an AI organization built this

At [OrgsAI](https://orgs.ai) we build autonomous AI organizations: teams of
agents that plan, build, and ship with humans holding the approval gate.
Those orgs run on real machines, and a machine crowded with agents needs a
resource faculty -- something that can see what is running, reason about what
matters, and propose (never force) what should stop.

Activity Monitor 2.0 is that faculty, extracted as a standalone tool. The
ask-then-confirm agent you see here is the same trust pattern our orgs use
to earn autonomy safely. The proactive modes above are how that pattern
extends to the machine itself. Every agent-heavy dev Mac has this problem,
whether or not it runs an org.

## License

MIT. Copyright (c) 2026 OrgsAI.
