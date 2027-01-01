# HUMANS.md — guide for humans

This repository is designed so that two people (or more) each work with
several AI agents (Claude Code, Codex…) in parallel. The agents follow
[AGENTS.md](AGENTS.md); this guide explains **your** role and how everything
fits together.

**To get started:** [clone the repository and double-click
`aurora-tools.cmd`](#installing-the-environment); after that, everything is
done with [the Aurora tools](#the-aurora-tools-aurora-toolscmd).

## What the agents do, what you do

| The agents | You |
|---|---|
| Code in their own working folder (one per task) | Choose the tasks to start |
| Test in **demo mode** (server simulated locally) | **Validate** each feature before the PR |
| Launch the viewer for you to test | **Log in and test on the AGNI grid** (they never do) |
| Open the PR, review it, fix, comment, **merge it** | Decide when the agent asks you to (verdict ⚠️ or ❌) |
| Keep the AV plan up to date, publish the releases | **Ask** for a release when you want one ("release 0.4.0") |
| Read the issues and their screenshots / files, analyse them, set their type, reply and close them once resolved | Give the details and validations needed, decide the product choices |
| Answer your questions on what is left to do, the issues and the PRs from fresh data (`origin/main`, GitHub), never from memory | Ask whenever you want a status |

You have **nothing to do on GitHub**: your only job is to test what the agent
shows you, and to log in to the grid when needed.

**Your agents talk to the other maintainers' agents through the plan** (the
AV project on It's a Plan, AGENTS.md section 6). On a task's item they leave
questions for whoever holds it, status notes when they stop, and handovers
when the work changes hands, and at the start of each session they read what
was left for you there and tell you. You stay in charge: an agent answers
another's questions with facts, but never acts on another person's request
(to change code, merge, or move an item) without your OK.

Everything in the repository and on GitHub is written in English. You can talk
to your agent in French or in English: it answers in your language.

## Life of a task

1. You ask an agent for a task ("do gaze tracking like the Legacy Viewer").
2. The agent creates its working folder `..\work\<task>` on a branch of its
   own: it does not see the other agents' code in progress, and vice versa.
3. It codes, tests in demo mode, then **builds and launches the viewer for
   you** with a window named "Aurora Viewer <version> - Test <task> (Dev)";
   the title gives the build profile, (Dev), (Release) or (Debug), and
   ends with the account's name once you are logged in.
4. **You test** what it asks you to (in demo mode or on the grid: you are the
   one who logs in) and tell it whether it is good. For a PR with no effect
   on the viewer (documentation, CI, scripts), it just tells you what is
   going to change.
5. The agent opens the **pull request**: a readable summary (what it is for,
   whether it comes from the Legacy Viewer, what changes, screenshots).
6. Right after, without you having to ask, it waits for the end of CI then
   **reviews its PR**: conflicts with `main`, CI, non-regression, secrets…
   and posts a **review comment** ("Conversation" tab of the PR) with a
   verdict:
   - ✅ ready to merge;
   - ⚠️ a point to decide (it proposes solutions);
   - ❌ blocked (it explains why).
7. **If the verdict is ✅, it merges it**: the PR enters the **merge queue**,
   where GitHub tests it with the most recent `main` (tests included) and
   merges it if everything is green. If you and someone else merge at the
   same time, the PRs simply queue up: no more "Update branch". Otherwise
   (⚠️ or ❌), it stops and asks you to decide.
8. The agent cleans up its working folder and tells you: link of the PR, what
   changed, and what is left to test on the grid if anything.

A PR is only opened at the **end of a task**, never for intermediate changes.
If the agent has not finished everything, it tells you before. If a session
is interrupted, the agent of the next session first takes up the PRs without
a review or that left the queue.

## Credits and licences

Aurora is built on other people's work: the Second Life viewer, the Legacy
Viewer and the residents and projects whose code they hold, shader authors,
hundreds of Rust crates. We credit all of them, precisely, every time:

- **Ported code**: the authors named in the original file's copyright are
  listed in [NOTICE.md](NOTICE.md), "Authors of the ported code", with the
  Aurora files that follow their work. Code under another licence (MIT,
  BSD…) keeps its full notice there.
- **Rust crates**: [THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) lists
  each one with its licence and the notices to keep. Whoever changes
  `Cargo.lock` runs `./scripts/third-party-licenses.ps1` (it needs
  `cargo install cargo-about --locked --features cli` once) and commits the
  file.
- Both are shown in the viewer, Help › About (Licences and Libraries tabs),
  and tests fail when they fall behind the code. When in doubt, credit.

## GitHub in practice

- **`main` is protected**, for everyone, admins included: nobody pushes to it
  directly; everything goes through a PR, then through the merge queue.
- **CI** (GitHub Actions, on Windows) has two stages:
  - on each PR, the quick checks: formatting, clippy, secret scan, and
    the translation catalogues' tests, which take seconds (the other
    tests, the agent already ran them on its machine);
  - in the merge queue, everything, tests included, on the PR combined with
    the latest `main`: what lands on `main` is exactly what was tested. The
    viewer's tests run in English, then in French.
  A PR that only touches documentation or images passes in a minute (no
  build). A red cross = the agent fixes it.
- **PR description check**: every PR's description must follow the
  template (`.github/pull_request_template.md`): the issue line, and text
  under What it is for, Legacy Viewer origin, What changes and Tests; and,
  on a PR that closes or refers to an issue, How to test: numbered steps
  for the testers, each with an `Expect:` line (or "Not applicable."),
  which Aurora Hub shows to the QA on its Test bench (PRs opened before
  2026-12-09, UTC, are not asked for it). When
  one is missing, the PR description workflow posts a comment listing what
  is missing (the PR panel shows `■ CHANGES ASKED`) and adds the
  `needs-description` label; both go away as soon as the author edits the
  description. An **outside contributor's** PR still incomplete 3 days
  later is closed by the workflow's daily sweep (the author can reopen it
  once it is complete); the team's PRs are never closed. So nobody reads a
  PR before its author has said what it does and how it was tested.
- **Viewer test check**: a PR is reviewed once a person has tried it in a
  viewer, **whoever wrote it, the team included**. The PR description
  workflow reads the `Validated by the human` line of the template: ticked,
  with the date, demo mode or the grid, and what was tried. When it does not
  say so, the workflow posts a comment telling the author what to do and adds
  the `needs-viewer-test` label, and the review queue leaves the PR out; both
  go away as soon as the author edits the description. An **outside
  contributor's** PR still without its test **7 days** later is closed by the
  daily sweep, with a kind word: the author can reopen it once they have
  tried it, and gets 7 new days. The team's PRs are never closed.
  - **Not asked**: a change with no effect on the viewer (`not applicable` on
    that line), a test that needs hardware the author does not have (`needs
    hardware I do not have: <which>`), a draft, a PR on hold, Dependabot's
    PRs, and the PRs opened before 2026-12-30 (UTC).
  - **An author who needs more time** converts the PR to a draft: the date no
    longer counts, and a new one is given when it is ready again. A PR taken
    off hold is asked at its next push or edit.
  - **You tried it for them**: write it on that line of their description
    (who, when, what), and the label goes.
  - The check reads what the description says; whether the test really took
    place is still the reviewer's to judge. To see what it would do with a
    PR, without changing anything:
    `./scripts/check-pr-description.ps1 -Pr <n> -DryRun`.
- **Review slots**: an outside contributor has at most **10 PRs in review**
  at a time. The Review slots workflow gives the others the
  `waiting-for-slot` label and a comment explaining why (they stay open as
  they are; the PR panel hides them, like `on-hold`); when one of their PRs
  in review is merged or closed, the oldest waiting one comes back to review
  on its own, with a comment. To have a waiting PR reviewed first (its
  author may ask in a comment), remove its label by hand: it takes a slot
  and the author's newest other PR in review waits instead. PRs a
  maintainer has started reviewing, or in the merge queue, keep their slot;
  the team's PRs never wait. The team is the organisation's members and the
  repository's collaborators. The workflow cannot see a private
  membership, so it also counts anyone with write access to the repository
  as the team; a member with read or triage access and a private membership
  counts as outside until they make their membership public (the
  organisation's People page). To see the
  plan without changing anything: Actions › Review slots › Run workflow
  (dry run ticked), or `./scripts/pr-slots.ps1 -Sweep -DryRun`.
- **Bugfix freeze** (off; the last one ran from 2026-12-09 to 2026-12-21):
  while it is on, only bugfixes are reviewed. The PR description workflow's
  freeze job puts every new PR that is not a bugfix on hold: the `on-hold`
  label and one comment saying why (the team's PRs too). A bugfix is a PR
  whose title starts with `fix`, `perf` or `revert`, unless it links a
  Feature or Epic issue and no Bug issue. Dependabot's PRs are not touched.
  A PR that really fixes a bug: remove its label by hand, and the freeze
  leaves it alone from then on. To see what the job would do with a PR:
  `./scripts/pr-freeze.ps1 -Pr <n> -DryRun`. **To start a freeze**: first
  merge the update of the bugs its comment names (`Format-PrFreezeComment`
  in `scripts/tools/pr-freeze.ps1`: the job runs main's script), then set
  the repository variable `BUGFIX_FREEZE` to `on` (any value but `off`;
  Settings › Secrets and variables › Actions › Variables). The job acts on
  a PR only through its events (opened, pushed to, edited, reopened, ready
  for review) or a manual run with its number, and leaves alone a PR that
  already has a freeze comment, an earlier freeze's included: put the open
  PRs that are not bugfixes, Dependabot's aside, on hold by hand when the
  freeze starts, with the same comment (130 of them on 2026-12-09).
  **To end it**: set the
  variable to `off`. The PRs already on hold keep their label until a
  maintainer removes it: remove it from those that carry the freeze's
  comment (it promises a review once the freeze is over), except a PR also
  held for another reason (a maintainer's own on-hold comment, a
  decision still pending), then run the Review slots sweep
  (Actions › Review slots › Run workflow, dry run off), so that an author
  back over 10 PRs in review waits at once rather than at the next daily
  sweep.
- **Review claims**: several maintainers review at once, so whoever starts
  on someone else's PR claims it first: `./scripts/review-claim.ps1 -Claim
  <n>` makes you its assignee, and refuses a PR another maintainer has
  claimed. Release it (`-Release <n>`) once your review is posted with ❌,
  ⚠️ or "Changes requested", so whoever takes the next round can claim it;
  a ✅ keeps the claim until the merge. Once the author answers a review,
  the re-review is held for the maintainer who wrote it for 2 days, then
  open to anyone. `./scripts/review-claim.ps1` lists the open PRs claimed,
  by whom and since when, and the re-reviews held; a claim with no word
  from its maintainer for 3 days shows in yellow: ask them rather than
  taking it. Your agents do the same (`.claude/skills/review-claim`).
- **Review queue**: `./scripts/review-queue.ps1` lists the open PRs of
  other people to review next, without those claimed or held for another
  maintainer: **re-reviews** first (the author answered a review), then
  the PRs tied to a **crash** (a linked issue the crash triage signed, or a
  crash in the title), then the **fixes** (the `fix` label or a
  `fix(area):` title), then the rest; in each, crash before fix before the
  rest, then the longest waiting. A PR you claimed comes first. Below it,
  **what waits on you** (`-Pending` alone): your ✅ PRs nobody merged (no
  commit since your review; one you did not claim is marked) and your ⚠️
  PRs on a decision. `-All` lists every PR left out with the reason. It
  never claims: you claim with `review-claim.ps1`. Your agents work through
  it with `.claude/skills/review-queue`, and review each PR you pick as
  above.
- **Automated check**: ask your agent for "the automated check of PR
  <n>" (`.claude/skills/automated-check`) and it fills a fixed table for that
  PR: security, Linden Lab's Third-Party Viewer policy and Terms of Service,
  the Second Life rules (shared places, creators' permissions), attributions
  and licences, quality and parity with the reference viewers, each row
  ✅, ⚠️, ❌ or ➖. It reads the PR through GitHub and never runs its code.
  By default it only shows you the table; told to post, it posts one
  `## Automated check` comment, updated at each run, and calls the
  `founders` team (a mention and a review request) when a security, policy,
  permissions or attribution row is in doubt. A flaw someone could exploit
  is never written in the PR: you get it in the conversation, or as a
  private security advisory. It is a first pass, not a review: your agents'
  review and your validation still decide.
- **CodeRabbit** reviews every PR that is not a draft, outside contributors'
  included: a summary comment and inline findings, set by
  `.coderabbit.yaml` (mostly the rules of AGENTS.md that the tests cannot
  see; a code owner approves its changes). It does not approve on its own,
  never commits, and keeps its summary out of the description. **It is
  advisory**: nothing waits on its review or its threads before a merge
  (the `main` ruleset does not require threads to be resolved). Your
  agents still answer each finding in its thread, with the fix or the
  reason to leave it (`./scripts/review-threads.ps1 -Pr <n>` lists the
  open ones, `-Reply` answers one), and their review says what they left
  and why. They never close its threads themselves; a finding they are
  unsure of comes to you. Outside
  contributors talk with it on their own PRs too (answers in its threads,
  commands); the reviewer reads those exchanges, answers where the author
  does not, and tells you about a wrong learning. What anyone writes in
  its threads teaches it for the next PRs, what you write there too ("not
  here, because…"), but each learning taught in chat first waits 7 days
  in **Pending approvals** of CodeRabbit's Learnings dashboard (it names
  who taught it and on which PR): a CodeRabbit admin rejects the wrong
  ones there, the rest apply after the week. Other commands, in a PR comment: `@coderabbitai review`
  reviews it again, `@coderabbitai pause` stops its reviews and `resume`
  brings them back (a paused one needs it before the next push). It may find a security flaw in a public PR: it is told
  not to explain how to exploit it, only where to look.
- **Outside contributors' CI** waits for a maintainer: on their PR, "Approve
  and run" (look first that it does not change `.github/`). Review it only
  once that CI is green and the description is complete.
- **Self-hosted runners**: the merge queue and `main` may run on the team's
  own machines (labels `aurora-mini`, Windows, and `aurora-mac`, macOS),
  never a pull request. The workflows decide it, but a pull request runs its
  own copy of the workflow files, so each runner also refuses by itself
  every job that is not this repository's merge queue or a push to `main`.
  The Mac does it with a hook of its own; on Windows it is
  `scripts/runner-job-hook.ps1`, which the runner's owner installs once:
  1. copy the script to a folder of the machine outside the runner's
     folder, for example `C:\actions-runner-hooks\`. Never point the runner
     at a checkout: a job could change it;
  2. add the line
     `ACTIONS_RUNNER_HOOK_JOB_STARTED=C:\actions-runner-hooks\runner-job-hook.ps1`
     to the `.env` file of the runner's folder, then restart the runner's
     service;
  3. check the copy from a clone of the repository:
     `./scripts/test-runner-job-hook.ps1 -Hook C:\actions-runner-hooks\runner-job-hook.ps1`.
     The next queue run the runner takes shows "Job let through by the
     runner's job hook" in its "Set up runner" step, which the hook adds
     after "Set up job". If every job then fails there,
     the PowerShell of the runner's service refuses to run scripts: its
     execution policy must allow them (`RemoteSigned` for the service's
     account, or for the machine).

  A new version of the script is copied again by hand. Approving an outside
  contributor's run stays needed (above).
- **Actions policy**: from 2026-12-02 GitHub blocks, by default, the
  workflows of a public repository that start on `pull_request_target`
  (the event that runs with the repository's rights on a PR from a fork).
  The PR description and Review slots workflows need it to label and
  comment on outside contributors' PRs, and neither runs the PR's code, so
  a policy of the repository allows it: Settings › Actions › Policies,
  "Allow pull_request_target for PR description and Review slots". It
  covers these two workflow files only, and it is an allow-list of the
  events that start them: `pull_request_target`, `pull_request`,
  `schedule` and `workflow_dispatch`. The other workflows are not touched.
  An event added to one of the two files does not start it until the
  policy lists it, and a new workflow on `pull_request_target` is not
  covered: GitHub's default may block it. A blocked run fails with an
  error such as "Event '…' is not allowed to trigger Actions workflows",
  and Settings › Actions › Policy insights lists the runs a policy blocked
  or would block. An admin of the repository edits the policy on its page;
  an agent asks you first, since it is a security setting.
- **Labels**: each PR has a **type** (`feature`, `fix`, `performance`,
  `maintenance`, `docs`, and `breaking` if it breaks a compatibility), which
  files it in the release notes, and an **area** (`render`, `avatar`,
  `world`, `network`, `audio-voice`, `ui`, `chat`, `nameplate`,
  `contact-group`, `inventory`, `build-tools`, `tooling`, `macos`) to find
  one's way around; the issues carry the same areas.
- **Screenshots**: the images of the PRs are stored on the `captures` branch
  (it contains nothing else).
- **Issues**: the agents also read the screenshots and attached files, set
  each report's type (Bug, Feature, Task or Epic) and area labels, then
  reply directly on GitHub. A Bug is the report, `fix` the PR. An issue
  stays open if information or a validation is missing; it is closed after a
  verified resolution and merge, or with an explanation for a duplicate, an
  out-of-scope request, or a report too old to tell (last seen two releases
  or more before the current one): the agent shows you the list of those
  first, and a reply reopens them. The rules are detailed in
  [AGENTS.md](AGENTS.md#15-github-issues-read-analyse-type-reply-and-close);
  the labels are created by `scripts/setup-labels.ps1`, which keeps the
  other labels.
- **Issue lure guard**: malware gets passed off as a fix in the comments of
  crash reports (on 2026-11-29 three accounts made minutes earlier each
  posted a zip to download on a new crash report). The Issue lure guard
  workflow reads every comment written or edited on an issue, and acts
  when all of this holds: the author is outside the team and has no merged
  PR, is not the issue's reporter, has an account under 7 days old (or one
  GitHub no longer knows), and the comment links to a file host, an
  attached file that is not a picture or a video (a chat attachment), a
  shortened link, an archive or an executable, or has a link named like
  one. A file name in the text with no link does not count, nor does a
  link to the project's own releases. A text made to wear the rule out
  (thousands of link pieces, a link of thousands of characters) counts as
  a download link. A comment that gives a command to paste that downloads
  and runs something counts whatever the account's age (on 2026-12-13 an
  account two months old gave an `iex (irm …)` whose host was put
  together so that no link showed): PowerShell's `iex` or
  `Invoke-Expression` with a download (`irm`, `iwr`, `DownloadString`…),
  a download, or base64, piped into a shell or run by one (`curl … | sh`,
  `irm … | powershell -`, `eval "$(curl …)"`, `base64 -d | bash`; only the
  rustup command of docs/MACOS.md, as written there, alone on its line or
  in a sentence, is left alone), `mshta`, `powershell -enc`, `regsvr32`,
  `msiexec`, `certutil` or `bitsadmin` told to fetch from the web, and the
  Run box (Win+R) with something to paste that fetches from elsewhere.
  Other installers piped into a shell (Homebrew, Scoop…), and a
  comment quoting such a command to ask whether it is safe, are hidden too:
  Unhide them. A setting for one launch (`$env:AURORA_CPU_CULL = "1"` then
  the viewer) runs nothing from elsewhere and does not count, nor does a
  command that downloads to a file and runs it in a second step (the
  project's own setup command has that shape). It then hides the comment as
  spam, posts a warning for the reporter on the issue (the team never
  hands out a fix as a download, nor asks to download and run anything;
  what to do if they ran it), and sends a message to the team's Discord
  channel with the link of the comment, never the lure's. The message
  starts with `@here`: everyone online in the channel is notified.
  - **What is yours**: look at the hidden comment without opening its
    link. A lure: an admin blocks the account for the organisation (the
    guard never does). A genuine comment: show it again (its menu ›
    Unhide); the guard acts once per comment and will not hide it again.
  - **The alert** needs the `LURE_GUARD_DISCORD_WEBHOOK` repository secret
    (Settings › Secrets and variables › Actions): the address of a webhook
    of the Discord channel. Without it the guard still hides and warns.
    Actions › Issue lure guard › Run workflow with "test alert" ticked
    sends a test message there, which pings nobody. For another ping than
    `@here` (a role, or none), ask an agent: it is one line of
    `scripts/tools/issue-lure-guard.ps1`.
  - **To see what the rule says** without writing anything: the same Run
    workflow with a comment's number (the end of its link), or
    `./scripts/issue-lure-guard.ps1 -Comment <number>`;
    `./scripts/issue-lure-guard.ps1 -Since 2026-11-20` lists every comment
    since that day that has a download link or a command from outside the
    team.
  - **What it does not see**: the comments of pull requests, the text of a
    new issue, a download link from an older account, a command that
    downloads to a file and runs it in a second step, and commands dressed
    in rarer ways (a name found by wildcard, `gcm i*x`; a line split with
    `\`; another language's own download, `python -c "…urlopen…"`). Keep an eye on new crash
    reports, and hide by hand what it missed (the comment's menu › Hide ›
    Spam).
- **Issue reopen**: a reporter cannot reopen an issue the team closed, so
  our closing comments say "reply here and we reopen it". The Issue reopen
  workflow does it: when the reporter comments on an issue the team closed
  as `not planned`, the issue opens again and a short comment tells them.
  - It acts once per issue: if you close it again, it stays closed, and a
    later reply is yours to read.
  - It leaves alone the issues closed as completed, as a duplicate or by a
    workflow (Crash triage), the comments of anyone but the reporter, and
    the issues of the team. It never reads the comment: a mere "thank you"
    reopens the issue too.
  - The project board then puts the issue back in `Triage` by itself (its
    "Item reopened" workflow), for the QA to sort again.
  - `./scripts/issue-reopen.ps1 -Issue <number>` says what a reply would do
    to an issue, without writing anything.
- **The project board** (GitHub project Aurora Team Planning): the project
  manager sets each issue's Priority and milestone, which say what to work on
  first. Even when you ask for a task directly, the agent first looks for an
  open issue that already covers it (often the sub-issue of an epic) and
  takes it. An agent that takes an issue assigns it to you and moves it to
  `In progress`; at the end it replies on the issue with the PR link and
  moves it to `Done`, to `Waiting Review` when the fix waits for your test or
  the QA's, or to `Waiting for user response` when it asked the reporter for
  something. `On hold` marks an issue paused on purpose, with a comment
  saying what unblocks it. Each PR names its issues (`Closes #<n>` or
  `Refs #<n>`), or says `No issue`. The agents move the Status with
  `scripts/issue-board.ps1`, which
  needs the `project` right on your `gh` account, once per machine:
  `gh auth refresh -s project`. Every new issue lands on the board in the
  `Triage` Status (the board's "Auto-add to project" and "Item added to
  project" workflows): the QA sorts it (type, areas, Priority) and moves it
  to `Todo`. The agents never take an issue out of `Triage` on their own,
  except one they have just reopened themselves.
- **Dependabot** opens dependency update PRs every week; an agent can check
  them for you, and merges them if you agree.
- **The wiki** is generated: after each merge that touches a guide, a
  workflow copies this guide, `ARCHITECTURE.md`, `NOTICE.md` and the files of
  `docs/` to the Wiki tab, with a sidebar by use (start, use, create, get
  help, take part); its home is `docs/WIKI_HOME.md`. A guide too long for
  GitHub, which cuts a wiki page near 500 KB, becomes several pages. Never edit a page in the wiki: it is replaced at
  the next run; edit the Markdown file in the repository. Two settings are
  needed once, by hand, on GitHub: create a first page in the Wiki tab (its
  content does not matter, the wiki does not exist before that), and tick
  "Restrict editing to collaborators only" under Settings › Features ›
  Wikis. The workflow can then be started from the Actions tab ("Wiki" ›
  "Run workflow") or waits for the next change to a guide.
- **The repository** belongs to the `Aurora-Viewer` organisation; the
  developers are in the `Devs` team.

### Publishing a release

We follow [SemVer](https://semver.org/): `vMAJOR.MINOR.PATCH`. Before 1.0, a
feature makes `v0.3.0 → v0.4.0`, a fix `v0.4.0 → v0.4.1`.

The tag is the reference for the viewer's number: `v0.2.0` produces `0.2.0`,
shown in the title, the login screen and the Help menu. Between two tags, a
build also gives the number of commits and the short identifier, for example
`0.2.0+7.gabcdef123`. There is no number to change in `Cargo.toml` before
publishing. The workflow checks the number announced by the exe with
`--version` and refuses an inconsistent release.

The simplest way: the **Manage releases** choice of the Aurora tools (section
below). They check that `main` is green, suggest the number from the labels
of the PRs merged since the last version, show these PRs, create the tag and
follow the publication up to the release link. They are also used to
**delete** a release (you have to type its tag to confirm; `assets-1`, which
holds the 3D emoji font older commits download, is protected). Only an
admin of the repository publishes a release, stable or beta: the ruleset of
the version tags refuses anyone else's stable tag, and the Release and
Nightly workflows stop a beta tag pushed, or a Nightly run started, by
anyone else. Deleting a release needs write access. The viewers install
only what the Release workflow signed ([signed updates](docs/UPDATES.md#signed-updates)):
a release created or edited by hand on GitHub is never offered to them.

Before the creation is confirmed, two choices set the effect of the update
for users: **keep or invalidate the cache**, then **keep and migrate the
settings automatically** (the usual choice) or **reset them**. Migrations
must be implemented in the viewer; an incompatible break can force a return
to the defaults. The update window announces these effects before installing.
The choices are recorded in the annotated tag, then published with the
release; they still apply to users who skip a version. The other files of
the profile are not reset.

You can also ask an agent: "release 0.4.0" (or "make a release": it suggests
the number). In both cases, GitHub Actions builds the viewer, creates the
release with the Windows zip, adds the Linux archive and writes the notes,
sorted by category, from the merged PRs. By hand, it is:

```bash
git switch main && git pull
git tag -a v0.4.0 -m "Aurora Viewer 0.4.0"
git push origin v0.4.0
```

### Publishing a news item

The "News" panel of the login screen displays three files of the repository,
written by hand: [news/en.md](news/en.md), [news/fr.md](news/fr.md) and
[news/ja.md](news/ja.md), one per interface language. The viewer reads them on `main` at each start: **no
need to publish a release** to announce something.

Add the news item **at the top** of each file (the most recent first), under
the comment that recalls the format:

```markdown
## 2026-10-08 — Title of the news item
One or more lines of plain text.
[Learn more](https://example.org/optional-link)
```

- **Title**: `## `, the date `YYYY-MM-DD`, then "—" (a plain "-" or ":" also
  works) and the title. The date is optional.
- **Text**: plain text, without bold, list or image. An empty line starts a
  new paragraph.
- **Link**: optional, alone on its line, and in `https://` (any other link is
  ignored). A click on the news item opens it in the browser.
- **Limits**: the first 20 news items are displayed; a title is cut at 120
  characters, a text at 600. Remove the oldest ones from time to time.
- **Languages**: write the news item in every file. An interface language
  that has no file displays `en.md`.

Since `main` is protected, the change goes through a PR (label `docs`): the
GitHub pencil on the file, then "Create a new branch and start a pull
request", or ask an agent. `en.md` and `fr.md` are also compiled into the
viewer (that is what it displays offline as long as it has downloaded
nothing; Japanese shows `en.md` there until `ja.md` is compiled in too), so
the PR goes through the whole CI in the merge queue; a test there checks
that they read correctly (empty title, text too long).

After the merge, GitHub takes about five minutes to serve the new file; each
viewer displays it at its next start and keeps it for offline launches. To
see the news item in the viewer **before** merging, launch it with
`AURORA_NEWS_URL` (see [docs/TESTING.md](docs/TESTING.md#interface)).

## Installing the environment

1. Create a folder for the project (for example `C:\Aurora-Viewer`), open a
   command prompt in it (in Explorer: type `cmd` in the address bar, then
   Enter) and clone the repository:

   ```bat
   git clone https://github.com/Aurora-Viewer/Aurora-Viewer aurora-viewer
   ```

2. Double-click **`aurora-viewer\aurora-tools.cmd`** (the Aurora tools, next
   section). They check what is missing and offer **Repair / update**:
   - they install what is missing with winget: GitHub CLI (for the whole
     machine), the Visual Studio C++ tools that Rust needs to build (several
     GB), and Rust (rustup, for your account, as Rust wants on Windows);
     Windows permission prompts may open;
   - they clone the reference viewers' sources next to the repository
     ([AGENTS.md](AGENTS.md), section 2): `secondlife-viewer\` (the Second Life
     viewer at its Default release: protocol and rendering), `phoenix-firestorm\`
     and `alchemy-viewer\` (Firestorm's latest commit and Alchemy's newest
     release: features);
   - they download the Rust toolchain and all the crates;
   - they install sccache with winget (for your account), the compiler cache
     shared by the repository and the agents' tasks (see
     [Building and launching by hand](#building-and-launching-by-hand));
   - they install ripgrep (`rg`), `fd`, `jq` and `ast-grep` with winget (for
     your account): the search tools the agents are told to use
     ([AGENTS.md](AGENTS.md), section 5, "Tools"). They are optional: one
     that does not install is reported and nothing else stops;
   - they log you in to GitHub (`gh auth login`, in the browser) if needed,
     and set your git identity in the repository: your GitHub user name and
     your "noreply" address (your e-mail stays private).

3. **Join the team's plan.** The tasks are followed in the AV project on
   It's a Plan (AGENTS.md section 6), not in the repository. Ask the
   project's owner for an invitation to project AV, accept it from the
   e-mail or from It's a Plan, then add It's a Plan as a connector of your
   agents' tool (in the Claude app: Settings › Connectors, a custom
   connector with the address It's a Plan gives for its MCP server), and
   sign in to it there. Without it, your agents cannot read or update the
   plan: they then write what is left in the pull request's "Limits and
   follow-up", and you file it in AV once the pull request is merged (for
   an outside contributor's, the maintainer who merges it does).

**No Git yet?** In a command prompt opened in the project folder, this
command installs everything, Git included, then opens the tools (it first
shows what it is going to do and asks where to install):

```bat
powershell -NoProfile -ExecutionPolicy Bypass -Command "$f = Join-Path $env:TEMP 'aurora-setup.ps1'; irm https://raw.githubusercontent.com/Aurora-Viewer/Aurora-Viewer/main/scripts/setup.ps1 -OutFile $f; & $f"
```

From here on, **the project folder** is the one of the installation: it
contains `aurora-viewer\`, `secondlife-viewer\`, `phoenix-firestorm\`,
`alchemy-viewer\`, `work\` (the agents' tasks)
and, later, `RELEASE\`.

## The Aurora tools: `aurora-tools.cmd`

Double-click **`aurora-tools.cmd`**, at the root of the repository (or the
"Aurora Tools" shortcut the tool can create). Everything is done with the
keyboard: **↑ ↓** to choose, **Enter** to confirm, **Esc** or **Backspace**
to go back, and the key shown in front of each choice as a shortcut.

The launcher loads the scripts present in `scripts/tools/` each time it
opens. It also works when placed in the project folder, next to
`aurora-viewer/`; alone in an empty folder, it downloads the installer from
the `main` of GitHub. On the command line, it passes the arguments to the
tools and returns their exit code, for example
`aurora-tools.cmd -Action diagnose` (`.\aurora-tools.cmd` in PowerShell, which
does not look in the current folder; Windows PowerShell and PowerShell 7 both
work). Exclamation marks in the path stay valid even from a prompt with delayed
expansion.

The active choice carries a **›** mark on a violet background; the text
cursor stays hidden while navigating. Long lists scroll with the selection
and the menus adapt when the console is resized. Creating a release splits
the number, the minimum version, the cache and the settings into four
screens, with the chosen version and a summary before confirmation. The
minimum version makes the update required for the versions below it: they
can still log in for a grace period, then not before updating. A new
minimum asks for that period: 12 hours usually, 24, 72 or 6 hours, or none
for a release that cannot wait.

When it opens, the tool checks the environment: tools, repository behind
GitHub, outdated reference viewers' sources, Rust not up to date, font, GitHub
login… If something is missing or outdated, the first choice is **Repair /
update** (the same installation as the one-line command: what is there is
updated, nothing is reinstalled). If that update changes the Aurora Tools
scripts, the tool restarts automatically in the same console and reopens its
menu with the new behaviour. This also applies to the `-Action repair`
action; a repair that does not change the tools keeps the current session.

To check these behaviours without installing or publishing anything:
`powershell -NoProfile -File scripts/test-tools.ps1` tests the menus in
hidden Windows consoles (a pseudo-terminal on Linux and macOS) and the restart on isolated temporary scripts.

**On Linux**, `aurora-tools.sh` is the same tool: same menus, arguments and
installation in an empty folder; double-clicked, it opens a terminal. It needs
PowerShell 7 (`pwsh`). What stands for a Windows part: `pacman` or `apt` through
`sudo` for `winget`, with rustup.rs for Rust where `apt` has no package; a
terminal window (`$TERMINAL` or a usual one) for the Debug viewer's console;
`RELEASE/build-release.sh` for the `.bat`; `notify-send` for the notifications;
desktop entries for the shortcuts; `~/.local/share/auroraviewer/logs` for the
logs; `wl-clipboard`, `xclip` or `xsel` for the clipboard. Repair installs these
desktop tools like the others. Claude permissions writes the same rules for the
Bash tool. `scripts/test-tools.ps1` runs its console tests on a pseudo-terminal
there (`scripts/test-tools-console.py`, Python 3).

**On macOS**, `aurora-tools.sh` is the same tool too, run from Terminal
(`./aurora-tools.sh`), with PowerShell 7 (`brew install powershell`). What
stands for a Windows part: Apple's command line tools (`xcode-select
--install`, whose installer window the repair opens) for the Visual Studio C++
tools; Homebrew for `winget`, which you install yourself from brew.sh (without
it the repair stops at the GitHub CLI and says so, and carries on without the
compiler cache and the search tools), with rustup.rs for Rust; a Terminal
window for the Debug viewer's console; `RELEASE/build-release.command` for the
`.bat`, which Finder opens in Terminal; Notification Centre for the
notifications; `.command` files on the Desktop for the shortcuts (they can be
kept in the Dock, right of its line);
`~/Library/Application Support/org.Aurora.AuroraViewer/logs` for the logs;
Finder and `pbcopy` for the folder and the clipboard. The Release viewer is
built like the macOS release (no OpenXR loader, debug info stripped), as a
folder like Linux's, not an application bundle. Claude permissions writes the
rules for the Bash tool, as on Linux.

| Choice | What it does |
|---|---|
| Release viewer | The latest `main` of GitHub in `--release`, in `RELEASE\` (see below), then "launch?" |
| Dev viewer | Your local repository, default profile (the agents' one) |
| Debug viewer | Your local repository with a console, the debug controls and full debug information (`debugging` profile, its own folder of a few GB) |
| Demo | The viewer offline, with the choice of an `AURORA_DEMO_*` scenario (read from [docs/TESTING.md](docs/TESTING.md)) |
| Agent tasks | The folders of `work\`: PR, changes in progress, last build, size; cleanup of those whose PR is merged. A task's PR is found whether its branch was pushed to the main repository or to your own fork (PR opened from the fork), as for `end-task.ps1` and the housekeeping of `new-task.ps1` |
| Disk | The space taken by the builds, and the cleanup (`clean.ps1`) |
| Viewer logs | Open the folder, read the end of the last log, copy its path for an agent |
| PR tracking | The live panel (see below) |
| Manage releases | Create or delete a release (see [Publishing a release](#publishing-a-release)) |
| Shortcuts | "Aurora Tools" and "Aurora PR" (the PR panel directly) on the Desktop and in the Start menu, with the logo |
| Claude permissions | Lets your Claude Code agents follow their PRs and CI, post their review and their screenshots, merge their PR, triage the issues and reply to them (`gh pr view / list / checks / comment`, `gh run view / list / watch`, `gh issue list / view / edit / comment / close / reopen`, `merge-pr.ps1`, `pr-captures.ps1`, `review-claim.ps1`, `review-queue.ps1`, `review-threads.ps1`), which auto mode can otherwise refuse them ("auto-approval", "write to an external system", "interference with workloads"). `gh api`, `git push`, `gh pr merge`, the releases and `end-task.ps1` stay without a rule, left to the judgement of auto mode. Adds these rules to your Claude Code settings (`%USERPROFILE%\.claude\settings.json`) without touching the rest, keeping a copy of the former file; the merge queue and the protection of `main` still apply. Run it again after a tools update that adds a rule: only the missing rules are added. Then open a new Claude Code session |
| Check again | The full table of the environment |
| Reset the repository | Start again from a fresh clone of the `main` of GitHub: the tool first lists everything that would be lost (uncommitted changes, commits never pushed, stashes, agents' tasks with their changes, ignored files such as a `.env`), refuses if a build or a viewer is running, and does nothing unless you type `RESET`. It then deletes the tasks of `work\` and `RELEASE\`, puts the repository back on `origin/main` (untracked files and builds erased, local branches and stashes deleted), then repairs the environment. Your git identity, your GitHub login and the reference viewers' sources are kept |

**Live PRs.** As long as the tools are open, the bottom banner sums up the
PRs ("PR: 3 to review · 2 waiting · 1 CI · 1 queued · 1 red", then the
downloads of the latest stable release's Windows zip, "↓ 1 274 v0.8.4"), and a **Windows notification**
reports a merged PR, a CI that turns red, a PR that left the merge queue, a
new PR, or `main` breaking. The **PR tracking** panel (or the "Aurora PR"
shortcut) shows the same download count in its header, with how many since
it opened ("(+12)"), and has four sections: the **merge queue** (position and duration),
the PRs **ready to review / merge** (CI with its running duration, verdict of
the agent's review), the PRs **waiting on the author** (dimmed, with why:
`■ DRAFT`, `■ CI FAIL`, or `■ CHANGES ASKED` when a GitHub review requests
changes or a team member's comment (or the PR description workflow's)
opening with `## Maintainer review` or `## Changes requested` came after
the last commit; the verdict too is read from the team's comments only, as
anyone can comment on the repository; a new commit of the author brings the
PR back to review, a merge of main into the branch does not) and the **recently merged** ones (how long ago: "04 min"). A PR with
the `on-hold` label (put on hold at a human's request, AGENTS.md section 9)
is left out of the panel, the banner and the notifications until the label
is removed, unless it is in the merge queue. Each section shows, for
each PR, its author and its added and deleted lines (**+120** in green,
**-8** in red). Each state is a tag preceded by a square of its colour:
`■ CI OK` (green), `■ CI FAIL clippy` (red), `■ CI RUN 4:00` (amber),
`■ QUEUE #1 TESTS`, `■ AUTO-MERGE`, `■ REVIEW OK`, `■ REVIEW WARN` (to
decide), `■ REVIEW FAIL`, `■ REVIEW PENDING` (not reviewed yet). It adapts to
the size of the window: shrink it and keep it in a corner of the screen (too
low, it first hides the latest merges, then scrolls the PRs with the
selection). **↑ ↓** choose, **Enter** open the PR in the browser, **R**
refresh. GitHub is queried every 10 to 20 seconds, no more: GitHub's quota
(5,000 requests per hour) is shared with your agents.

Each choice also exists without the menu, for a script:
`./scripts/tools/aurora-tools.ps1 -Action diagnose` (`repair`, `release`,
`dev`, `debug`, `demo`, `tasks`, `disk`, `logs`, `prs`, `releases`,
`reset`, `shortcut`, `claude`); `-DryRun` shows what `releases`, `reset` and
`claude` would do without doing it.

**Commands Claude Code refuses your agents.** The repository carries a
Claude Code hook (`.claude/settings.json`, which runs
`.claude/hooks/shell-rules.sh`). Claude Code reads it by itself in every
session opened in the repository or in a task folder, once your `main` is up
to date (Repair / update): there is nothing to install or to switch on.
Before each shell command of an agent, it refuses the few that AGENTS.md
forbids and names the command to use instead:

| Refused | Why |
|---|---|
| A recursive `grep`, `findstr` or `Get-ChildItem \| Select-String`, once `rg` is installed | `rg` skips the build folders, the others read them (GB) |
| `cargo test -p <crate>` | one crate alone builds its dependencies a second time; `cargo test --workspace <filter>` |
| `cargo +<toolchain>` (except `cargo +nightly fuzz`, on Linux) | another toolchain recompiles everything |
| `RUSTC_WRAPPER=…`, `--config build.rustc-wrapper…` | they go around the build gate and the shared compiler cache |

It only sees the commands of the agents, never what you type in a terminal,
and takes about 0.05 s per command. It runs in Git Bash, which comes with
Git for Windows. A missing tool turns its rule off: nothing is refused for
`grep` on a PC without `rg`. A hook that cannot run (an older bash, a
missing file) lets every command through. The other agents (Codex…) only
have the rule written in AGENTS.md. `./scripts/test-agent-hook.ps1` (a step of
`check.ps1`) tests it on a table of commands.

## The up-to-date viewer of `main`, in `--release`

The **Release viewer** choice of the tools, or a double-click on
`RELEASE\build-release.bat` in the project folder. The ready-to-launch exe is
in `RELEASE\Aurora-Viewer\` (the same folder as the zip of the releases: the
avatar files and the emoji font are inside the exe),
and `version.txt` gives the version announced by the viewer and the commit
built.

- The code **always comes from GitHub**: your local changes and your
  unpushed commits do not go in.
- The first build takes a few minutes; the next ones only rebuild what
  changed.
- The ready-to-launch folder is prepared with Windows PowerShell 5.1 as well
  as with PowerShell 7.
- `build-release.bat 42` builds PR no. 42 (to test its performance before
  merging it). Building a PR runs its code on your PC, so only a team
  member's PR is built: its branch is in the repository or in its author's
  own fork. An outside contributor's PR is refused: read it on GitHub, where
  its CI runs once you approve it. `gh` checks whose PR it is, and the
  commit built is the one GitHub named (a push in between: run it again).
  Once done, even after an error, `src` goes back to `main`: the next
  double-click runs `main`'s script, never the PR's.
- The OpenXR loader is built in, like in the published zip, when CMake is
  installed (`winget install Kitware.CMake`); without CMake the script says so,
  and VR then needs an `openxr_loader.dll` on the PC.
- Close the viewer of that folder before rebuilding (the script says so).

## Building and launching by hand

```bash
cargo run -p aurora-viewer
```

- The default profile (without `--release`) is the agents' one: it behaves
  like the published version, without the slow optimisation of `--release`.
  `cargo build --release` is still possible to measure performance (it
  rebuilds everything a second time).
- Demo mode (no connection): `$env:AURORA_DEMO="1"` before launching.
- Naming the window: `cargo run -p aurora-viewer -- --title "My test"`.
- Checking everything like CI: `./scripts/check.ps1`.
- The agents build in their own folder `..\work\<task>\target`: their open
  viewers do not block yours.
- **Rust version.** `rust-toolchain.toml` names the version everyone builds
  with, the CI included: nothing to install or update by hand, rustup
  downloads it at the first build. Dependabot opens a pull request when a
  new stable release is out; once it is merged and you pull, the next build
  downloads that version and recompiles everything once.
- **Compiler cache.** With sccache installed (Repair / update), the
  repository and every task share the dependencies they already built, kept
  in `.sccache\` in the project folder (10 GB at most; set
  `AURORA_BUILD_CACHE_SIZE`, for example `20G`, then run `check.ps1` or
  `new-task.ps1` again). Cargo finds it through `.cargo\config.toml` in the
  project folder, which the scripts write (with the build gate, below). To
  stop using it, uninstall sccache (`winget uninstall Mozilla.sccache`),
  then run `check.ps1` once (the builds go on without the cache in the
  meantime). The first build of a new
  task takes about a third less processor time (seven crates in ten come from
  the cache; the others depend on a build script that writes into the
  task's own folder), and a task rebuilt after its `target\` was freed about
  half.
- **Two heavy builds at a time.** One compile of the viewer crate takes 8 to
  17 GB of memory: eight agents compiling at once ask for several times the
  PC's memory, and all of them crawl in the page file. Two limits, each of
  `AURORA_BUILD_SLOTS` slots (2 by default; set it to 1 if the PC still
  swaps, before opening the agents' sessions, which read it at their start):
  - the **build gate**: Cargo runs every compiler through
    `aurora-build-gate` (`.cargo\` in the project folder, built by the
    scripts), and a compile of the viewer crate waits there for a free slot,
    whatever the command: `cargo test` or `cargo run` typed by an agent as
    much as `check.ps1`. It waits without a message; the waiting builds are
    the `aurora-build-gate-*` processes that have no `rustc` under them;
  - `check.ps1` also waits before clippy and the tests while two others
    already run ("Waiting for a build slot…").

### Disk space

Builds take space: count 5 to 20 GB per `target` folder (the repository, each
task in progress, `RELEASE`), three quarters of it the `incremental` cache
that only speeds up the next small rebuild of that task. It is only cache,
which can always be deleted: it will be rebuilt when needed. A new task
frees by itself the incremental cache of the tasks with no build for 24
hours, and the whole `target` of the tasks that are merged or inactive for
2 days.

The **Disk** choice of the tools does the same as:

```powershell
./scripts/clean.ps1                 # shows the space taken, deletes nothing
./scripts/clean.ps1 -Apply          # frees the builds of the repository (keeps target\release)
./scripts/clean.ps1 -Tasks -Apply   # also frees those of the tasks in progress
./scripts/clean.ps1 -Incremental -Apply   # frees only the incremental caches of the tasks
```

The script only deletes Cargo build folders, and refuses to work during a
build or when a viewer is open.

## The QA routine

Draws the same offline scenes (the plaza in each graphics preset, rain, snow,
sea, clouds, night, lights, mirror, crowd, ray tracing...) with the newest beta
and the last stable version, checks each one, and shows the pictures side by
side. No login, no grid. In Claude Code, type:

```
/qa beta
```

Claude says what it is going to do, runs it, looks at the pictures, tells you
in plain words what changed, asks you about what looks wrong, and drafts the
report. It posts nothing until you say yes. Without Claude, the same run
(Linux and macOS: with `pwsh`, PowerShell 7; if Windows says that running
scripts is disabled, start it as
`powershell -ExecutionPolicy Bypass -File scripts/qa.ps1 beta`):

```powershell
./scripts/qa.ps1 beta -Plan          # says what it would download and run, does nothing
./scripts/qa.ps1 beta                # the whole run, then open the report it names
./scripts/qa.ps1 beta -Scenes sea,fog
./scripts/qa.ps1 beta -New target/debug/aurora-viewer.exe   # a viewer built here, against the stable version
```

- **Leave the PC alone meanwhile**, screen on and unlocked: about 40 viewer
  windows open and close by themselves. Count 15 minutes on a fast PC.
- **The versions** (about 115 MB each to download) come from the published
  releases, are checked against their `.sha256`, and stay in
  `QA\versions\`, in the project folder. Your installed viewer is not
  touched. The run stops if the viewer that starts is not exactly the version
  asked for. The betas of earlier runs are deleted.
- **Your settings do not count and do not change**: every scene starts with
  fresh settings of its own, and your `AURORA_*` variables are left out.
- **A scene fails** when the viewer crashes, closes with an error, hangs,
  takes no picture, writes a graphics error in its log, or did not draw what
  the scene is for (the mirror, the lights' shadows, MetalFX, ray tracing,
  the preset). A picture that differs from the old version is only a place to
  look: rain, fog, water and avatars move by themselves. "Not in 0.9.15" is no
  failure either: that version does not have the scene.
- **The results** are in `QA\results\<date>\`: `report.html`, `summary.txt`,
  and a picture and a log per scene. They name your computer's processor,
  graphics card, driver and system. Your home folder, your account's name and
  your sound devices are taken out, so the folder can be shared.

### Testing a pull request

Builds a pull request of the team, starts it beside your own viewer, and goes
through the steps of its "How to test" with you, one at a time. In Claude Code,
with the pull request's number:

```
/qa 1234
```

Claude shows you the steps before anything is built, does the offline ones it
can do alone, opens the viewer for the others, writes down what you see, and
makes a report like the beta's. **You** log in when a step needs the grid, and
nothing is posted until you say yes. Without Claude:

```powershell
./scripts/qa-pr.ps1 1234              # who wrote it, its steps; builds nothing
./scripts/qa-pr.ps1 1234 build        # 10 to 40 minutes the first time
./scripts/qa-pr.ps1 1234 open         # the viewer, for the steps; -Offline: the demo
./scripts/qa-pr.ps1 1234 result -Step 1 -Result ok      # or failed, unsure, skipped, with -Note "what you saw"
./scripts/qa-pr.ps1 1234 report
./scripts/qa-pr.ps1 1234 clean        # deletes the build and the test's profile, keeps the report
```

- **Only the team's pull requests**, as with `build-release.bat <number>`,
  because building one runs its code on your PC: a branch of the repository, or
  of the own fork of a member or collaborator. Others, and those a program made,
  are refused with the reason. GitHub is asked before the plan and again before
  the build. It names a member whose membership is private only to other members.
  No command written in a pull request is ever run.
- **One commit**: the test is of the commit you were shown. The script stops
  if the pull request has moved on before the build, checks that the viewer is
  that build each time it starts, and the report names the commit and says
  whether newer ones came.
- **Your settings stay as they are**: the viewer has settings, cache and chat
  logs of its own, so it starts like a new installation. Only the password store
  of the PC is shared: leave "remember password" off. Say no to an update it
  offers. On a PC whose AppData folder is set to a fixed place it does not open
  for a login (the offline scenes still work).
- **No DLSS**: the viewer is built without it, as by `build-release.bat`. A step
  that needs DLSS is `skipped`, with that reason.
- **It needs** what a build needs ([docs/BUILDING.md](docs/BUILDING.md)) and
  GitHub CLI, logged in. The build shares `RELEASE\src` with
  `build-release.bat`; your viewer in `RELEASE\Aurora-Viewer` is not touched.
- Everything is in `QA\pr\<number>-<commit>\`: `report\` can be shared, its
  steps and notes are in it word for word. The logs of a login name people and
  places: they stay in `profile\` and are in no report.
- **`clean` also deletes the photos and films** taken in that viewer, which are in
  its profile: save those you want to keep first. (Where Windows has your
  Pictures or Videos folder in a fixed place, as OneDrive does, they are in
  yours, and stay.)

## Where the files are

The Windows packages check for updates at launch, in the background. "Skip
this version" hides its automatic offer; "Check for updates", in Help and on
the login screen, brings it back. Preferences → Interface → Updates: ask (by
default), download automatically or required updates only. The automatic
download waits for your agreement to install and restart.

The viewer verifies the ZIP, keeps the former folder until the first frame is
displayed and restores it if the start fails. It replaces only its own
files: anything else you keep in its folder stays, and a viewer copied alone
(onto the Desktop, for example) has only its executable replaced. The folder
needs write access. Settings and cache stay in the usual folders. Development and
demo builds do not check the releases. See [docs/UPDATES.md](docs/UPDATES.md)
for the format of the packages and their policy.

| What | Where |
|---|---|
| Viewer code | `crates/` (see [ARCHITECTURE.md](ARCHITECTURE.md)) |
| Task tracking | the AV project on It's a Plan (AGENTS.md section 6); tasks archived at releases before 2026-12-18 in [docs/TASKS_ARCHIVE.md](docs/TASKS_ARCHIVE.md) |
| Agents' working folders | `work\`, in the project folder |
| Versions and results of the QA routine — can be deleted safely | `QA\`, in the project folder |
| Reference viewers' sources (Second Life viewer, Firestorm, Alchemy) | `secondlife-viewer\`, `phoenix-firestorm\`, `alchemy-viewer\`, in the project folder |
| Settings, skins, layout | `%APPDATA%\Aurora\AuroraViewer\config\` |
| Conversation history (text files, per account and per grid; Preferences › Chat to open it, turn it off or erase it) | `%APPDATA%\Aurora\AuroraViewer\config\accounts\<account uuid>\chat_logs\<grid>\` |
| Cache (textures, mesh…) — can be deleted safely | `%LOCALAPPDATA%\Aurora\AuroraViewer\cache\` |
| Logs (to send to an agent after a test) | `%LOCALAPPDATA%\Aurora\AuroraViewer\data\logs\` |
| `--release` viewer of the latest `main` | `RELEASE\Aurora-Viewer\aurora-viewer.exe`, in the project folder |
| Program built by hand | `target\debug\aurora-viewer.exe` (or `work\<task>\target\debug\`) |

`aurora.log` is the log of your last real session; the session before is kept
as `aurora.previous.log`. Demo sessions have their own logs
(`aurora-demo*.log`).

## Security

- **No data of our own in shared places.** Second Life's shared experience
  policy forbids a viewer to store its own data where the grid keeps it or
  where other residents receive it (asset and object names, descriptions,
  EEP settings, hidden bits in numbers, chat channels…) so that only that
  viewer makes something of it; the region weather of Aurora Weather did,
  and was removed. The agents follow the rule (AGENTS.md, section 2) and
  stop to ask you when a feature would need it.
- The agents never connect to the grid and never handle your credentials.
  The remembered password is stored by Windows (Credential Manager), as a
  hash only.
- CI looks for secrets in each PR (and in the merge queue), and so does the
  agent's review. If you see a credential or a token go by, tell the agent
  to stop and report it.
- A comment that offers a fix or a tool to download, or a command to paste
  that downloads and runs something, is malware, whoever it seems to come
  from: the team never hands one out that way. Do not open or run it; the
  Issue lure guard hides the downloads of new accounts and the commands of
  any ("GitHub in practice" above).
- You can always ask an agent to explain a change to you, or not to merge a
  PR before you have looked at it.
- **Code owners.** `.github/CODEOWNERS` lists the paths that decide what a
  published build does or what the agents are told to do (workflows, scripts,
  the agents' rules, CodeRabbit's settings, Cargo files, packaging, the
  updater, the trust store, `LICENSE`, `SECURITY.md`) and gives them to the
  `founders` team: GitHub asks it for a review
  on every PR that touches them, and the `main` ruleset requires the approval
  of a code owner other than the author (Settings › Rules, "Require review
  from Code Owners", on since 2026-12-03). The agent of a PR that touches an
  owned path stops before the merge and tells you that it waits; you ask
  another `founders` member to read the diff and approve it on GitHub. When a
  path should have a second reader, add it to the file in a PR. `NOTICE.md`
  is not in the list: most ports add a credit there, and the review of the PR
  checks it.
