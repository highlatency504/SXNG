<div align="center">
  <img src="docs/media/sxng-banner.png" alt="SXNG — x64 compatibility engine" width="100%" />

  <h1>SXNG</h1>
  <p><strong>A modular compatibility engine for Xbox Series software on Windows x64.</strong></p>

  [![CI](https://github.com/highlatency504/SXNG/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/highlatency504/SXNG/actions/workflows/ci.yml)
  [![MIT License](https://img.shields.io/badge/license-MIT-13bca4?style=flat-square)](LICENSE)
  [![Platform](https://img.shields.io/badge/platform-Windows%20x64-0078D4?style=flat-square)](#build-from-source)
  [![Rust](https://img.shields.io/badge/engine-Rust%202024-dea584?style=flat-square&logo=rust&logoColor=white)](Engine/)
  [![Tauri](https://img.shields.io/badge/launcher-Tauri%202.13-24c8db?style=flat-square&logo=tauri&logoColor=white)](UI/)
  [![Stage](https://img.shields.io/badge/stage-early%20development-f0ae42?style=flat-square)](docs/STATUS.md)

  **[Get started](#get-started) · [Roadmap](https://github.com/highlatency504/SXNG/issues/1) · [Build](#build-from-source) · [Contribute](#contribute) · [Architecture](docs/ARCHITECTURE.md)**
</div>

---

SXNG combines a native Rust engine, a Windows D3D12 backend and a Tauri launcher. Our aim is faithful execution, accurate graphics and predictable frame times through explicit interfaces, reproducible tests and measurable performance improvements.

> [!IMPORTANT]
> SXNG is in active early development. The launcher can import and inspect local software, and the engine can execute synthetic x64 guests through verified services. Graphics support is experimental. Commercial game playability and a general-purpose release are still in development.

## Get started

For users exploring the current development build:

1. [Build SXNG](#build-from-source) and open the launcher.
2. Go to **Library** and use **Add folder** or **File** to select your local installation.
3. Select an entry and choose **Inspect executable** to review its PE headers and imported modules. The inspection is read-only.
4. Follow [current development status](docs/STATUS.md) and report reproducible problems in [Issues](https://github.com/highlatency504/SXNG/issues).

The launcher has library, controller navigation, local preferences and experimental sessions for synthetic guests through `sxng-runner`. See the [launcher guide](UI/README.md).

## What's being built

| Subsystem | Current milestone |
| --- | --- |
| **Launcher & library** | Local import, catalog persistence, PE inspection and gamepad navigation |
| **Guest execution** | Synthetic x64 EXE/DLL, clock, TLS, threads and file services verified in the laboratory |
| **Graphics & memory** | Experimental D3D12.X, fences, descriptors, GPU copies, compute and XMem adapters |
| **Shaders & presentation** | Translation, pipelines, drawing and frame output in development |
| **Title services** | Streaming, input, audio, saves and session integration planned across the roadmap |

### Architecture

```mermaid
flowchart LR
    UI[Tauri / Svelte launcher] --> RUN[Session runner]
    RUN --> PE[PE loader & inspection]
    RUN --> HLE[Compatibility services]
    HLE --> MEM[Memory & storage]
    HLE --> GPU[Graphics translation]
    GPU --> D3D[Windows D3D12]
    GPU --> SH[Shaders & pipelines]
```

The engine separates guest ABI, session ownership and native host resources. Read the [architecture and design decisions](docs/ARCHITECTURE.md) for the module boundaries and the [engine guide](Engine/README.md) for the runner interface.

## Build from source

### Requirements

| Tool | Purpose |
| --- | --- |
| Windows x64 | Host platform (a recent Windows 11 build is recommended for development) |
| Git with SHA-256 repository support | Clone and contribute |
| PowerShell 7 | Unified development commands |
| Node.js 24 and pnpm 10.7.0 | Tauri launcher frontend |
| WebView2 runtime | Windows launcher window |
| .NET 10 SDK | Existing WinUI integration checks |
| Rustup and MSVC x64 C++ Build Tools with Windows SDK | Rust engine and native guest fixtures. The toolchain is pinned in `Engine/rust-toolchain.toml`. |
| Python 3 | Laboratory tests |

### Clone, build and run

```powershell
git clone https://github.com/highlatency504/SXNG.git
Set-Location SXNG
git rev-parse --show-object-format
./dev.ps1 status
./UI/SXNG.Tauri/dev.ps1 build -Profile Release
./UI/SXNG.Tauri/target/x86_64-pc-windows-msvc/release/sxng-launcher.exe
```

The first build resolves the pinned Rust and frontend dependencies. Subsequent builds reuse that checkout's intermediate files. The shared `dev.ps1` still supports engine and existing WinUI builds during the launcher integration.

### Verify and reproduce

```powershell
./dev.ps1 verify
```

The separate [lab branch](https://github.com/highlatency504/SXNG/tree/lab) contains the synthetic test sources and reproducible recipes. From the product root, clone it once into the sibling directory if you have no existing lab checkout:

```powershell
git clone --branch lab --single-branch https://github.com/highlatency504/SXNG.git ../SXNG-Lab
./dev.ps1 verify -Area Engine -Profile Release -Suite Guest
./dev.ps1 verify -Area Launcher -Suite Library
./UI/SXNG.Tauri/dev.ps1 verify -LabRoot ../SXNG-Lab
./dev.ps1 verify -Suite Metadata
```

For D3D12-capable hardware, run `./dev.ps1 verify -Area Engine -Profile Release -Suite Graphics`. Set `SXNG_LAB_ROOT` to reuse an existing lab checkout from a different worktree. See the [verification manual](docs/VERIFICATION.md) for detailed kits and hardware test recipes.

## Contribute

[![Roadmap](https://img.shields.io/badge/ROADMAP-open%20tasks-13bca4?style=for-the-badge)](https://github.com/highlatency504/SXNG/issues/1)
[![Ready tasks](https://img.shields.io/badge/TASKS-ready%20to%20claim-238636?style=for-the-badge)](https://github.com/highlatency504/SXNG/issues?q=is%3Aissue+is%3Aopen+label%3Aroadmap+label%3A%22type%3A+task%22+label%3A%22status%3A+ready%22)
[![Pull requests](https://img.shields.io/badge/PULL%20REQUESTS-review-8250df?style=for-the-badge)](https://github.com/highlatency504/SXNG/pulls)

Contributors share one task queue, branch conventions and verification requirements.

1. Pick a **ready** roadmap task and comment `/claim`. Wait for the bot to confirm the assignment. Add your intended edit scope to the issue.
2. Update your checkout from `main`, create `work/<block>-<topic>` and use a separate worktree for concurrent tasks.
3. Read [AGENTS.md](AGENTS.md), the [shared development skill](.agents/skills/sxng-development/SKILL.md) and the task's relevant architecture contract.
4. Implement the task, run the matching verification suite, and open a draft PR. Link the issue with `Closes #n` for a completed task or `Refs #n` for a partial delivery.

Use `/unclaim` to release a task. Roadmap automation updates dependency readiness and PR labels. Record decisions and verification evidence in the shared issue and PR.

| For | Start here |
| --- | --- |
| Developers | [Contributing](CONTRIBUTING.md) · [Development workflow](docs/WORKFLOW.md) |
| Engineering guide | [AGENTS.md](AGENTS.md) · [Current status](docs/STATUS.md) |
| Engine engineers | [Architecture](docs/ARCHITECTURE.md) · [Technical roadmap](docs/ROADMAP.md) · [Engine](Engine/) |
| Test contributors | [Lab](https://github.com/highlatency504/SXNG/tree/lab) · [Verification](docs/VERIFICATION.md) |

## License and credits

SXNG's own code is published under the [MIT License](LICENSE). See [Credits](CREDITS.md), [Third-party components](THIRD-PARTY.md) and the [publication policy](docs/RELEASES.md) for attribution and other applicable terms. Game files, platform SDKs and third-party assets are outside the project's code license. SXNG is independent and unaffiliated with the companies whose products it supports.
