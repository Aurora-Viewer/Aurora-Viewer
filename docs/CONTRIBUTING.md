# Contributing

You don't need to write code to help:

| You like to… | Start here |
|---|---|
| **Test** | [Report a bug](https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose), after a look at [Reporting bugs](BUG_REPORTING.md) |
| **Suggest** | the [feedback board](https://feedback.aurora-viewer.org), where everyone can vote |
| **Translate** | [Translating the viewer](TRANSLATING.md) |
| **Code** | [Build from source](BUILDING.md), then the rest of this page |
| **Talk** | [Discord](https://discord.gg/TK4nbMGmKt) |

## How the repository works

This repository is worked on by humans together with AI agents, each agent on
its own task in its own git worktree:

- [AGENTS.md](../AGENTS.md) — rules for AI agents (testing, safety, PRs, reviews)
- [HUMANS.md](../HUMANS.md) — how the repository works for humans
- [ARCHITECTURE.md](../ARCHITECTURE.md) — scope, crates and file layout
- [docs/TASKS_ARCHIVE.md](TASKS_ARCHIVE.md) — tasks archived at
  releases before 2026-12-18; everything else, open or finished, is in the
  AV plan (AGENTS.md section 6)
- [docs/BRANDING.md](BRANDING.md) — palette, logos, icons and UI rules
- [docs/TESTING.md](TESTING.md) — test switches (demo scenarios,
  captures, diagnostics) and profiling
- [docs/IK_EDIT.md](IK_EDIT.md) — frozen-pose skeleton editor

Pull requests follow the [pull request template](../.github/pull_request_template.md),
whose How to test section gives the testers their steps. A check lists what
a description is missing, and maintainers review a PR
once its description and its CI are complete. An outside contributor's PR
still incomplete 3 days later is closed, and can be reopened once it is
complete. The description also says that a person tried the change in a
viewer, on what date and how, or why it needs no test; without it, the pull
request waits, and an outside contributor's is closed after 7 days and can be
reopened once it was tried.
Each outside contributor has up to 10 pull requests in review at
a time; the others wait in a queue and come back to review on their own,
oldest first.

Aurora follows three reference viewers, whose sources are expected next to the
repository (AGENTS.md, section 2): the network protocol and the rendering follow
the Default release of the Second Life viewer (`../secondlife-viewer`, from
[secondlife/viewer](https://github.com/secondlife/viewer)); the features follow
the better of Firestorm (`../phoenix-firestorm`, from
[FirestormViewer/phoenix-firestorm](https://github.com/FirestormViewer/phoenix-firestorm))
and the newest release of Alchemy (`../alchemy-viewer`, from
[AlchemyViewer/Alchemy](https://github.com/AlchemyViewer/Alchemy)).

Questions and ideas are welcome on [Discord](https://discord.gg/TK4nbMGmKt).

## AI use

Aurora is made by people: developers, QA testers who test each version on
the grid, a project manager, a community manager and moderators. Some
contributors use AI coding assistants to help write code, and we say so
openly.

- **No AI in the viewer you download**: no AI feature, no AI model, nothing
  sent to an AI service.
- **AI never sees your password**: the AI tools run only on the developers'
  computers while they write code. Your password goes from your computer to
  the grid you log in to (Linden Lab, for Second Life), and nowhere else.
- **[AGENTS.md](../AGENTS.md) is not part of the viewer**: it holds the
  guidelines for contributors who use AI, so that those tools follow strict
  rules. Its first rule forbids them to connect to Second Life or to handle
  any user name or password.
- **No AI-generated art**: images, sounds, icons and design are made by
  people.
- **Every change is tested by a person** before it is merged, then by QA
  testers on the grid.

Questions and answers, and the details:
[AI use policy](https://auroraviewer.com/ai-policy/).

## Security

Found a vulnerability? Please report it privately, not in a public issue:
[SECURITY.md](../SECURITY.md) explains how, and what happens next.
