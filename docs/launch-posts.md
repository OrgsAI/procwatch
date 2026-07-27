# Launch posts

**System of record:** OrgsAI tenant cell

`~/.orgsai/repos/orgs-ai/projects/activity-monitor-2-0/launch-posts.md`

(company-root Project `activity-monitor-2-0`). Edit there first; this file is a
public mirror for anyone browsing the GitHub repo.

---

## X / Twitter

Activity Monitor 2.0 is a Mac process dashboard with a passive agent you can ask things like "what's pid 240 and why is it using 2 GB?" or "anything safe to clean up?"

It proposes cleanups; you still confirm every kill. Localhost only, pure Rust, no crates.

Built by Claude Fable 5 at OrgsAI. Humans set the goal and approved the ship.

Next up: a proactive agent that reclaims swap and idle waste, with autonomy you control.

https://github.com/OrgsAI/ActivityMonitor2.0

## LinkedIn

We open-sourced Activity Monitor 2.0.

If you develop on a Mac, especially with AI coding agents, you already know the mess: dozens of near-identical processes, dead dev servers still resident, swap climbing, and Apple's Activity Monitor giving you a sortable list instead of an answer.

Activity Monitor 2.0 is a localhost dashboard that adds the missing context (worktree, branch, port, live/dead, network peers, parent chain) and a passive ask agent. You can question the machine state, it proposes cleanups, and every kill still needs an explicit confirm.

It is one pure-Rust binary with no crate dependencies. Point it at a model CLI you already have (`claude -p`, Ollama, or anything that reads stdin) if you want the agent.

An autonomous engineering org at OrgsAI (Claude Fable 5) built it because the org needed a resource faculty for its own machine, then we extracted it and published it.

The roadmap is to move from ask-only to a proactive agent that watches for swap-heavy idle processes and dead servers, with an autonomy ladder you choose: ask, propose, guarded act, or autonomous. You still own the envelope.

Repo: https://github.com/OrgsAI/ActivityMonitor2.0

If you try it on a busy agent Mac, tell me what you would actually let an agent kill without asking.
