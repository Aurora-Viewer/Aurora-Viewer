---
name: review-queue
description: Work through the maintainers' review queue - the follow-up of AGENTS.md section 8 step 0, then what already waits on the human (their approved PRs to merge, their reviews left on a decision), then a pick from the queue of others' PRs (re-reviews, crash fixes, fixes, the rest), each reviewed through the review-claim routine. Use when the human asks what to review next, asks to review the next PR, or asks to work through the review queue.
---

# Work through the review queue

This routine only chooses what to review. Each PR it picks is reviewed
through the `review-claim` routine (claim, review as AGENTS.md section 11
says, release by verdict); nothing of the review is restated here. The
queue's rules are in `scripts/tools/review-queue.ps1`. Windows:
`./scripts/review-queue.ps1`; Linux and macOS:
`pwsh ./scripts/review-queue.ps1`.

## 0. Follow-up first

Once per session, before anything else: AGENTS.md section 8, step 0, as it
stands (housekeeping, your human's own PRs, the issues).

## 1. What already waits on your human

```
pwsh ./scripts/review-queue.ps1 -Pending -Json
```

- `kind: merge`: your human's ✅ is the last review, the author committed
  nothing since, and nobody merged it. The merge is your human's question
  (AGENTS.md section 1, rule 5, and section 8, step 9). With
  `claimed_by_you: false` it slipped by: say so, and claim it
  (`review-claim.ps1 -Claim <n>`) before taking it further.
- `kind: decision`: your human's ⚠️ left a decision open (a hand or grid
  test, a product choice). Read what it waits for. Other maintainers may
  still claim these PRs.

Put every item in one dialog to your human, then carry each to its end
(merged, or the decision posted) before step 2. Re-reviewing one goes
through the `review-claim` routine like any other PR. Nothing listed: go on.

## 2. A pick from the queue

```
pwsh ./scripts/review-queue.ps1 -Json -Top 8
```

Never pick on your own. Offer the first entries, in the queue's order, in a
dialog (several answers allowed, the first marked as recommended): number,
author, title, kind and notes (`claimed by you`, `CI waits for Approve and
run`, `conflict with main`, a crash issue). An empty queue: say so and stop.

## 3. Each PR picked

Review it through the `review-claim` routine, which claims it first. A
claim refused since (another maintainer took it): say so and offer the next
entry. When the PRs picked are done, report to your human and offer the
next ones.
