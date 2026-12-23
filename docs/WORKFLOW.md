# Development workflow

## Claim and prepare

Use the GitHub [ready tasks](https://github.com/highlatency504/SXNG/issues?q=is%3Aissue+is%3Aopen+label%3Aroadmap+label%3A%22type%3A+task%22+label%3A%22status%3A+ready%22) view, comment `/claim` on an available issue and wait for confirmation. Use `/unclaim` to release it. State the intended scope before broad changes. Review the current issue, architecture and related PRs.

Start from the agreed upstream revision and create `work/<block>-<topic>`. Independent Git worktrees make concurrent tasks easier to isolate. Keep each product change focused on one roadmap issue.

## Implement and verify

Use `./dev.ps1 status`, `build` and `verify` to reuse your checkout's normal build output. Follow [architecture](ARCHITECTURE.md) and the contract for the subsystem. Document changes to public contracts, lifecycle and persistent formats. New test programs and synthetic fixtures belong on `lab`. See [verification](VERIFICATION.md) for suite commands.

Keep source files focused, select explicit names, validate external inputs and document unsafe invariants. Review the diff, formatting, build and relevant reproduction. Record the exact source revisions and limitations.

## Product and lab delivery

Open a draft PR targeting `main` for product changes. Use `Closes #n` when the work completes the issue, or `Refs #n` for an incremental delivery. Open a separate PR based on and targeting `lab` for synthetic test changes; use `Refs #n` and cross-link related product and lab PRs.

Keep the exact product and lab revisions in the PR evidence. Test both revisions together when a change spans them. Preserve the independence of the product build. Reviewers check contracts, lifecycle, evidence, and third-party notices. Roadmap automation updates dependency readiness and task labels.

Use your own public Git identity, review `git diff --check` and staged changes, and keep generated output, credentials and user data outside version control.
