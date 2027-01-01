<!-- Keep these headings. The PR description check asks for the issue line
     and for text of your own under What it is for, Legacy Viewer origin,
     What changes and Tests, and How to test when the PR closes or refers
     to an issue ("No" or "Not applicable" is enough where it fits); a pull
     request is reviewed once they are there, and once the "Validated by the
     human" line under Tests says that a person tried the change.
     One line per issue: "Closes #<n>" if this PR resolves it, "Refs #<n>"
     if a part or a validation stays pending; "Part of #<epic>" in plain
     text when the issue belongs to an epic (a "Refs #<epic>" line invites
     the close of the epic, which only the project manager closes).
     "No issue" is for a feature, a performance or refactoring change whose
     work has no issue, or for a PR with no effect on the viewer
     (documentation, CI, scripts, dependency updates); a "fix" PR always
     names its Bug. -->
Closes #

## What it is for

<!-- 2 or 3 simple sentences, from the user's point of view. -->

## Legacy Viewer origin

<!-- Yes / no. If yes: the viewer and the files and functions followed
     (AGENTS.md section 2: the Second Life viewer's Default release for the
     protocol and the rendering; the better of Firestorm and Alchemy for
     features, and why that one), e.g. Second Life viewer,
     indra/llcharacter/llmotioncontroller.cpp, updateMotionsByType. -->

## What changes

<!-- By area, in short bullets. Options added with their default value. -->

- **Interface:**
- **Rendering:**

## How to test

<!-- For the testers, who test it in a build: numbered steps in the viewer,
     each followed by what they should see, for example
     1. Open the world map.
        Expect: the region shows within a second.
     Required when this PR closes or refers to an issue; "Not applicable."
     for a change a tester can't see (docs, CI, scripts, a refactor). -->

## Screenshots

<!-- Demo mode screenshots (scripts/pr-captures.ps1). -->

## Tests

- [ ] `scripts/check.ps1` green (fmt, clippy, tests)
- [ ] Demo scenarios: <!-- AURORA_DEMO_* variables used -->
- [ ] Validated by the human before the PR: <!-- required, tick it: date, demo or grid, what was tried and seen; "not applicable" for a PR with no effect on the viewer (docs, CI, scripts); "needs hardware I do not have: ..." when only that hardware can test it -->

## Limits and follow-up

<!-- What is not done, one line each, grid checks included. With access to the team's plan: the task's AV issue (AV-n) and the AV issues added for what is left, or `No AV issue`. Without it: leave the lines, the maintainer who merges files them. -->
