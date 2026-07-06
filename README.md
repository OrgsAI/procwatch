# Activity Monitor 2.0

The process monitor your Mac should have shipped with. One dashboard to see,
understand, and safely kill everything running on your machine, with the
context Apple's Activity Monitor cannot give you. It ships as `procwatch`,
a single pure-Rust binary.

Activity Monitor 2.0 was built end to end by **Claude Fable 5**, Anthropic's
frontier model, working as an autonomous engineering org at
[OrgsAI](https://orgs.ai). Humans set the goal and approved the result; the
org designed, wrote, tested, shipped, and open-sourced it. This tool is an
artifact of that org managing its own machine.

![Activity Monitor 2.0 on a busy dev Mac](docs/screenshot.png)

One pure-Rust binary. **Zero dependencies**: no crates, no npm, no Electron,
no cloud. It shells out to the system tools that already know the answers
(`ps`, `lsof`, `sysctl`, `vm_stat`, `git`) and serves one dashboard page,
bound to `127.0.0.1` only.

## What Apple's Activity Monitor cannot tell you

Apple's Activity Monitor gives you names and numbers. Activity Monitor 2.0
gives you answers:

| You wonder | Activity Monitor shows | Activity Monitor 2.0 shows |
|---|---|---|
| What is this process actually doing? | a name and a number | full command, live network peers (reverse DNS'd), telling env vars, parent chain |
| Which dev server is this, and is it alive? | another `node` row | git worktree + branch + port, flagged LIVE or DEAD |
| Is it safe to kill? | guesswork | protected-process guardrails, busy-build detection, whole-tree kills behind a confirm |
| Which of my 30 agent processes are idle? | 30 identical rows | grouped per app, helper roles labeled, idle sessions surfaced |
| Why is my machine slow? | a sortable list | swap, compression, and wired memory truth at the top of the page |

Two things it does especially well:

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
git clone https://github.com/orgsai/procwatch
cd procwatch
./procwatch      # builds once, serves http://127.0.0.1:7788, opens your browser
```

Options:

```
procwatch [port] [--review SECS] [--llm "CMD"]

  port           listen port on 127.0.0.1 (default 7788)
  --review SECS  opt in to a proactive operator review every SECS seconds
                 (off by default: each pass spends your own tokens)
  --llm CMD      the local model CLI the operator thinks with
                 (default: claude -p; also via the PROCWATCH_LLM env var)
```

## The operator: bring your own model

Activity Monitor 2.0 includes an optional *operator*: a live agent with
oversight over your processes. Ask it "anything safe to clean up?" or "what is pid 240 and
why is it using 2 GB?" and it reasons over the same snapshot you see.

It thinks with a model CLI already on your machine. If you use
[Claude Code](https://claude.com/claude-code), it works out of the box:
prompts are piped to `claude -p` on your subscription, no API key, and
nothing about your machine leaves your existing model relationship. Any
command that reads a prompt on stdin and prints a reply works:

```bash
./procwatch                                  # default: claude -p
./procwatch --llm "ollama run llama3.2"      # fully local
PROCWATCH_LLM="llm -m gpt-4o-mini" ./procwatch
```

The rule is strict: **the operator proposes, you dispose.** Its suggestions
become a checklist you tick and confirm. It has no kill capability of its
own, and everything else works with no model connected at all.

## Safety

- Binds to localhost only; never reachable off your machine.
- Every kill is an explicit confirm in the UI, then a `SIGTERM` (never `-9`).
- A protected denylist (`kernel_task`, `launchd`, `WindowServer`, ...), plus
  guards against pid <= 1 and the tool killing itself.
- "Idle agent" candidates exclude any session with a `tsc`/`eslint`/
  `git commit`/`next build`/`prisma`/`vitest` descendant, so an in-flight
  build or commit is never offered up.
- The proactive review loop is opt-in, because it spends your tokens.

## Why an AI organization built this

At [OrgsAI](https://orgs.ai) we build autonomous AI organizations: teams of
agents that plan, build, and ship with humans holding the approval gate.
Those orgs run on real machines, and a machine crowded with agents needs a
resource faculty; something that can see what is running, reason about what
matters, and propose (never force) what should stop.

Activity Monitor 2.0 is that faculty, extracted as a standalone tool, and
the org built it for itself before we decided to share it. The propose-then-confirm
operator you see here is the same trust pattern our orgs use to earn autonomy
safely. Every agent-heavy dev machine has this problem, whether or not it
runs an org.

## License

MIT. Copyright (c) 2026 OrgsAI.
