---
name: sxng-development
description: Implement and verify focused SXNG engine, launcher and synthetic test changes using the shared engineering workflow.
---

# SXNG development

1. Read [AGENTS.md](../../../AGENTS.md), [status](../../../docs/STATUS.md) and the assigned issue. Run `./dev.ps1 status`.
2. Claim a ready task and inspect its related architecture contracts, acceptance criteria and PRs. Work on an independent branch and worktree from the agreed base.
3. Implement a focused change using explicit types, validated interfaces and resource ownership. Document architectural decisions and native invariants where applicable.
4. Use the [verification guide](../../../docs/VERIFICATION.md) to select reproducible tests. New synthetic test sources belong on `lab`. Record the exact source revisions, commands and outcomes.
5. Review the diff and open a linked PR following the [development workflow](../../../docs/WORKFLOW.md).

Refer to [architecture](../../../docs/ARCHITECTURE.md), [roadmap](../../../docs/ROADMAP.md) and [provenance](../../../docs/PROVENANCE.md) as required.
