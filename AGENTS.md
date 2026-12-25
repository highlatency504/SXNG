# SXNG development instructions

- Use English for project documentation, code identifiers, commit messages, issues, and pull requests.

- Start with `./dev.ps1 status`, [current status](docs/STATUS.md) and the assigned issue. Identify the base revision, worktree and existing changes before editing.
- Keep production sources in `Engine/` and `UI/`; keep contracts and engineering decisions in `docs/`. Synthetic tests, test generators and reproducible recipes belong on `lab`, outside the product checkout. Respect `SXNG_LAB_ROOT` when set. Reuse build intermediates and remove temporary run outputs after recording results.
- Follow the [architecture](docs/ARCHITECTURE.md). Keep PE parsing independent of platform services, keep native ABI adaptation within the owning module, and use explicit session, device and resource ownership. Validate caller-controlled inputs. Define failure, cleanup, concurrency and retry behavior.
- Use the pinned Rust 2024 toolchain and the strict TypeScript and Svelte conventions of the launcher. Keep implementation readable through clear names and types. Put explanatory material in documentation and omit explanatory source comments. Document contracts and unsafe invariants in the relevant design document, including alignment, lifetime, ownership and threading. Preserve legal notices and required tool directives.
- Record a short design decision when an architectural boundary, durable format, cross-process contract or compatibility policy changes. Include context, considered options, decision, consequences and validation. Apply the [provenance policy](docs/PROVENANCE.md) to external material.
- Follow the [development workflow](docs/WORKFLOW.md). Claim a ready issue, use a focused `work/<block>-<topic>` branch from upstream, and preserve existing changes and commit authorship. Use independent worktrees for concurrent tasks.
- Verify with `./dev.ps1 verify` and the relevant [lab suite](docs/VERIFICATION.md). Report exact product and lab revisions, commands, environment, outcomes and skipped cases. Review staged paths and run `git diff --check` before committing.
- Open a focused product PR against `main`, linking the issue. Submit lab changes separately against `lab` with cross-links. Keep technical discussion, decisions and reproducible evidence in the shared issue and documentation.
