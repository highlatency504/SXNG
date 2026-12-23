# Contributing to SXNG

Read [current status](docs/STATUS.md) and the [development workflow](docs/WORKFLOW.md). Use the prerequisites and lab checkout described in the [README](README.md).

1. Choose a [ready roadmap task](https://github.com/highlatency504/SXNG/issues?q=is%3Aissue+is%3Aopen+label%3Aroadmap+label%3A%22type%3A+task%22+label%3A%22status%3A+ready%22). Comment `/claim` and wait for assignment.
2. Start a `work/<block>-<topic>` branch from upstream `main`. Forks may publish the branch in their own repository and open a PR against upstream. Keep the scope aligned with the task.
3. Build and verify with `./dev.ps1 verify` and the relevant lab suite. Report revisions, commands, environment, results and limitations. Add new synthetic regression cases to `lab`.
4. Open a draft product PR linked to the roadmap issue. Use `Closes #n` for a completed task or `Refs #n` for a partial delivery. Submit a separate lab PR when necessary and cross-link both.

Follow [AGENTS.md](AGENTS.md) and the applicable architecture contracts. Contributions must be original work or material you have permission to submit under the applicable license. Retain all required upstream notices and [document provenance](docs/PROVENANCE.md). Keep user data, private paths, credentials and generated output out of Git.

Use English in repository documentation, commit messages, issues, and pull requests. Keep discussion respectful and constructive. When reporting defects, prefer minimal synthetic reproductions that other contributors can run.
