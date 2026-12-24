# Third-party components

This development inventory is based on `Engine/Cargo.lock`, the launcher manifests and applicable upstream notices. The [release checklist](docs/RELEASES.md) requires verifying the actual distribution contents and including the corresponding licenses and notices.

SXNG's own code is under [MIT](LICENSE). Third-party components retain their licenses. Record source, revision, authorship, license and modifications under the [provenance policy](docs/PROVENANCE.md).

## Rust engine

| Cargo dependencies | Declared SPDX expression |
| --- | --- |
| serde, serde_core, serde_derive 1.0.230; serde_json 1.0.157 | MIT OR Apache-2.0 |
| itoa 1.0.19; proc-macro2 1.0.107; quote 1.0.47; syn 2.0.119 and 3.0.10 | MIT OR Apache-2.0 |
| memchr 2.8.4 | Unlicense OR MIT |
| unicode-ident 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| zmij 1.0.23 | MIT |
| windows and windows-core 0.62.2; windows-sys 0.61.2; windows-collections 0.3.2; windows-future 0.3.2 | MIT OR Apache-2.0 |
| windows-implement 0.60.2; windows-interface 0.59.3; windows-link 0.2.1; windows-numerics 0.3.1; windows-result 0.4.1; windows-strings 0.5.1; windows-threading 0.2.1 | MIT OR Apache-2.0 |
| cc 1.15.0; find-msvc-tools 0.1.18; shlex 2.0.1 | MIT OR Apache-2.0 |
| [miniz_oxide 0.9.1](https://github.com/Frommi/miniz_oxide) | MIT OR Zlib OR Apache-2.0 |
| [adler2 2.0.1](https://github.com/oyvindln/adler2) | 0BSD OR MIT OR Apache-2.0 |

The lockfile includes procedural macros and build dependencies. Exact license texts are available from the source packages at their locked versions.

## Shader instruction tables

Operation names and opcode numbers in `Engine/compat/shader-ir` are extracted from LLVM 22.1.8 under Apache-2.0 WITH LLVM-exception. The crate includes its [provenance record](Engine/compat/shader-ir/PROVENANCE.md) and [license](Engine/compat/shader-ir/LICENSE-LLVM.txt).

## Native graphics memory backend

The [AMD Address Library](Engine/compat/xg-xs/vendor/addrlib/PROVENANCE.md) is incorporated under MIT from a pinned GPUOpen PAL revision. Its original notices are preserved. The SXNG C++ wrapper uses the GFX10.3 CPU address backend for tiled layouts. The provenance record contains the revision and hashes of original and modified files.

## Windows launcher

| Direct package | Use and terms |
| --- | --- |
| [Microsoft.WindowsAppSDK 2.7.2](https://www.nuget.org/packages/Microsoft.WindowsAppSDK/2.7.2) | WinUI and runtime. See package license.txt and NOTICE.txt, including redistribution requirements for self-contained runtime DLLs. |
| [Microsoft.Windows.SDK.BuildTools 10.0.28000.3231](https://www.nuget.org/packages/Microsoft.Windows.SDK.BuildTools/10.0.28000.3231) | Build tools, subject to [SDK terms](https://aka.ms/WinSDKLicenseURL). |
| [Microsoft.Windows.SDK.BuildTools.WinUIAnalyzer 0.8.0](https://www.nuget.org/packages/Microsoft.Windows.SDK.BuildTools.WinUIAnalyzer/0.8.0) | MIT build-time analyzer with PrivateAssets=all. |

The restored development graph also includes the following components.

| Dependency | Terms and scope |
| --- | --- |
| Microsoft.WindowsAppSDK.AI, Base, DWrite, Foundation, InteractiveExperiences, ML, Runtime, Search, Widgets and WinUI 2.7.2 | Review the individual SDK component notices and terms, including ML and WinUI. |
| Microsoft.Web.WebView2 1.0.3719.77 | BSD-3-Clause; LICENSE.txt and NOTICE.txt. |
| Microsoft.Windows.AI.MachineLearning 2.5.103 | Windows ML Runtime terms and ThirdPartyNotices.txt. |
| System.Numerics.Tensors 9.0.0 | MIT, LICENSE.TXT and THIRD-PARTY-NOTICES.TXT. |
| Microsoft.Windows.SDK.NET.Ref 10.0.26100.57 | Microsoft.Windows.SDK.NET.dll and WinRT.Runtime.dll are listed in the [SDK redistributables](https://learn.microsoft.com/en-us/legal/windows-sdk/redist#microsoftwindowssdknetref). |
| Microsoft.Windows.SDK.BuildTools.MSIX 1.7.251221100 | MSIX build tools, sdk_license.txt and NOTICE.txt. |

Use the restored project.assets.json, executable dependency manifest and actual output manifest to determine package redistribution obligations. See [Windows App SDK deployment](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/self-contained-deploy/deploy-self-contained-apps). The complete runtime notice collection is a release deliverable.

## Artwork

The project banner and application artwork are original generated assets created for SXNG and credited in [CREDITS.md](CREDITS.md). The launcher does not distribute game artwork.
