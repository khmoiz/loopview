# What loopview is for

loopview is for one situation: you run several coding agents as a pipeline, with a review step, and you are not watching it.

In my setup a large model plans the work as cards on a task board. Cheaper models take one card each and write the code. Reviewer models accept or reject each card, and a rejected card goes back for rework. This runs for hours.

When I come back, the board tells me where the cards are. It does not tell me whether the pipeline is working. loopview does, on one screen. It changes nothing by default. Actions run only when you set them up in your own config file.

Every example below is from the built-in demo board. Run `loopview --demo` to see the same screen. The names and numbers are made up.

## How it helps

### "Is anything stuck, and why?"

The Flow page lists each stuck card with the reason and the next step:

```
! stuck   OPS-4    executor  worker-haiku     35m  worker stopped twice
                                                   └ retry on the higher model
! stuck   API-18   reviewer  reviewer-sonnet  12m  needs orchestrator: triage
```

A running card that is taking too long is marked too: `API-12 … 1h 10m ▲ slow: over 1h`.

Without this I would open each agent's session to find out which one stopped.

### "What is waiting on me?"

The owner queue is the list of cards that cannot move until I decide something, oldest first:

```
◆ Owner queue  API-20 4d 14h · WEB-14 1d 22h · OPS-6 1d 22h   (paused: resume or archive?)
```

A card that waits four days for a yes or no is the costliest item on the board. Nothing is failing, so it is easy to miss.

### "Is review catching things, or is everything rework?"

The Health page shows the share of cards that passed review on the first try, against a limit:

```
pass_at_1          0.72   green 0.9 or more; amber 0.6 or more   ● amber
escalation_rate    0.2    green 0.1 or less; amber 0.25 or less  ▲ amber
done_without_ack   2      green 0                                ✕ red
```

The Cards page shows the tries per card. The Fails page counts the rejection causes: three from the executor, two from the orchestrator, one from the spec. If most rejections come from the spec, the fix is better cards, not a better worker model.

### "Which model did the work?"

The Models page has one row per model that ran, with a flag when a profile asked for one model and another one served it:

```
claude-sonnet-5-5   14 runs   91.0% cache hit   $ 3.12   fallback from claude-opus-5-5
```

A silent fallback changes both quality and cost, and nothing else on the board shows it.

### "What did the rework cost?"

The Tokens page shows mean input tokens per try. On the demo board the first try costs 520 k tokens, the second 1.1 M and the third 1.4 M. A card that needs three tries costs about six times a card that passes once. That number is the argument for writing a clearer card.

## What it can do

| You want to | Run |
|---|---|
| See it work with no setup | `loopview --demo` |
| Watch a live loop | `loopview --board <name>` in the project folder. It reloads when a file changes. |
| Look at a finished run | The same command. It reads files, so the loop does not have to be running. |
| Start on the cards that matter | `loopview --filter "API-12 OPS-4"` |
| Get a text summary in a script or CI log | `loopview --plain` |
| Let another program read the flow | `loopview --json`. In my setup the orchestrator reads this to see which cards are stuck. |
| Use it over SSH or in a terminal without colour | It works at 80 columns, and `NO_COLOR=1` keeps every state readable as a symbol and a word. |

## What other tools do well

I ran three of these on my machine and read the source of the fourth. I also searched each one's code for the features below, so this list comes from use and source, not from home pages.

If your agents are not a pipeline with a review step, one of these is the better tool.

### agtop

[github.com/ldegio/agtop](https://github.com/ldegio/agtop) · JavaScript, one file, no dependencies · GPL-2.0

An htop for Claude Code and Codex sessions. It needs no setup at all: `npx @ldegio/agtop` found every past session on my machine and showed the cost, tokens, tool calls and context use of each. `agtop -j` gave me the whole history as JSON in one command.

**Does well:** zero setup, context-window pressure per session, live CPU and memory per agent process, per-tool history.

### agent-top

[github.com/kannandreams/agent-top](https://github.com/kannandreams/agent-top) · Rust · MIT

Observability for five agent harnesses plus anything that sends OpenTelemetry spans. `agent-top report` gave me a month of cost by harness from the transcripts already on disk. It reported where its data ran out: how many tokens ran on models it had no price for, instead of a guess.

The part I did not expect: it found two orphaned MCP server processes on my machine. One was 26 days old. No agent owned either process any more.

**Does well:** cost reports by harness, model, project or day. It also covers orphaned MCP servers, a context-window timeline, and advice rules such as "this server has answered no calls in ten minutes".

### agent-deck

[github.com/asheshgoplani/agent-deck](https://github.com/asheshgoplani/agent-deck) · Go · MIT

A session manager, and much more than its front page says. You start, attach to and group agent sessions in one terminal. `agent-deck needs-me` lists the sessions waiting for you across profiles and remote machines. I ran its commands on an empty profile only, so what I know of it with live sessions is from its code and guides. A "conductor" session can supervise the others, answer routine questions, and send the rest to your phone.

**Does well:** control. It starts and stops agents, which loopview never will. Also: waiting-session detection, budgets that warn or stop a session, recovery when every session on a host dies at once.

### AgentBoard

[github.com/ayandexyz/agent-board](https://github.com/ayandexyz/agent-board) · Go · read from source, not run

A Kanban board in the terminal where each ticket gets its own git worktree and its own agent in a tmux pane. A coordinator model writes the worker prompts, and you approve them before they run.

**Does well:** it is the board and the runner in one program. Tickets move through backlog, in progress, review and done, and you merge the result from the same screen.

I did not run this one. Its README says MIT, but the repository has no license file. I have no Go installed to build it from source.

## What loopview adds

The tools above watch agent sessions, or manage them. I searched the code of all four for these and did not find them:

- **Review outcomes as numbers.** The share of cards that pass review on the first try, the tries per card, and the rejection causes by who caused them. Some tools have a review column or show a reviewer sub-agent. None measure what review decided.
- **What a rework costs.** Tokens per try, so the second and third attempt at a card have a price.
- **Which model served a run, against which one was asked for.** A flag on the row when they differ.
- **Limits on loop quality.** Other tools set limits on cost, memory or idle time. loopview's limits are on first-pass rate, escalations and cards closed without an acknowledgement, and one red limit turns the whole header red.

Two more things exist elsewhere in a different form:

- **What waits on you.** One tool lists waiting sessions. loopview lists waiting cards, with the age of each and the decision it needs.
- **Stage per work item.** One tool has board columns you move tickets through. loopview shows the stage the loop itself reports, with the reason a card stopped and the next step.

## When not to use it

- **Your loop has no export.** loopview reads three JSON files in its own format. Today only my loop writes them. The files in [`demo/`](../demo) are the reference if you want to write an exporter.
- **You want cost and tokens for plain Claude Code or Codex sessions.** Use agtop or agent-top. They need no setup and their prices are real list prices.
- **You want to start, stop or steer agents.** Use agent-deck or AgentBoard. loopview is read only by default, and its actions are opt-in, each one a command you set.
