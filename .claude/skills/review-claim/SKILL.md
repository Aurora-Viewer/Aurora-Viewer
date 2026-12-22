---
name: review-claim
description: Claim someone else's pull request before reviewing it, so no other maintainer reviews it at the same time, and release the claim once the review hands it on. Use when the human asks to review someone else's PR, or asks which PRs other maintainers have in hand.
---

# Review someone else's PR under a claim

The rules are in AGENTS.md section 11 ("Someone else's PR is claimed before
you read it"). This routine only adds the claim and the release around the
review; the review itself follows AGENTS.md as it stands (section 11, and
section 8 for the merge). Windows: `./scripts/review-claim.ps1`; Linux and
macOS: `pwsh ./scripts/review-claim.ps1`.

1. **Claim it before reading anything else** (the PR your human named):

   ```
   pwsh ./scripts/review-claim.ps1 -Claim <n>
   ```

   If it is refused (another maintainer claimed it, a re-review held for
   its previous reviewer, or your human's own PR), tell your human and stop
   there. Never remove another maintainer's assignment.
   `pwsh ./scripts/review-claim.ps1` lists every claim and hold.

2. **Review it** as AGENTS.md section 11 says, and post the comment.

3. **After posting, by verdict:**
   - ❌ blocked, ⚠️ needs a decision, or `## Changes requested`: release it
     (`pwsh ./scripts/review-claim.ps1 -Release <n>`), so whoever takes the
     next round can claim it.
   - ✅ ready to merge: keep the claim until the PR is merged. If your
     human decides not to merge it, release it.

4. **Stopping without a review** (your human sends you elsewhere, a blocker
   you cannot judge): release it and tell your human why.
