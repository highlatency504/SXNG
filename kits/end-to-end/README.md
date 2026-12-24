# End-to-end session

This kit builds a synthetic EXE title and plays complete sessions through `sxng-runner`. It requires Windows x64, Python 3 and MSVC x64. Pass the runner from a build that also contains the compatibility modules and their import libraries.

```powershell
cargo build --workspace --release --locked --target x86_64-pc-windows-msvc
python -B kits/end-to-end/check.py <engine>/target/x86_64-pc-windows-msvc/release/sxng-runner.exe
```

## Session

`scene.c` links the seven compatibility modules. Each launch negotiates the clock and file services, configures the graphics address space, reads `scene.pak` through a DirectStorage file object, tiles its texture into XMem pages and resolves it through a second mapping of those pages. It then restores the latest save, applies the scripted interaction, checks APU heap address translation, writes the composed frame and stores a new save. The CPU composes the frame. `check.py` calculates every frame and save independently and compares all bytes.

A failed phase ends the session with its number as marker and exit code, and its status as value.

| Phase | Number | Phase | Number |
| --- | --- | --- | --- |
| Greeting | 1 | Interaction | 6 |
| Memory | 2 | Audio memory | 7 |
| Asset | 3 | Frame | 8 |
| Texture | 4 | Save | 9 |
| Restore | 5 | Service probe | 10 |

## Cases

| Case | Expected result |
| --- | --- |
| E01 | Cold launch, interaction, save and relaunch continue from the persisted state. |
| E02 | Relaunching without interaction reproduces the frame. |
| E03 | Equal sessions in two installations write equal bytes and do not affect each other. |
| E04 | A title update resumes the saved state and reports the previous build. |
| E05 | A missing asset or damaged save names its phase, writes nothing and allows recovery. |
| E06 | Linkage lists the seven modules without missing symbols. |
| E07 | Missing modules are named, and the runner returns without a dialog. |
| E08 | Transitive, symbol, damaged image and initialization failures are distinguished. |
| E09 | The reported search order matches the module that Windows loads. |
| E10 | A DLL guest resolves compatibility modules. |
| E11 | Services without an implementation are listed as `E2E_PENDING`. |
| E12 | Altered import and export tables end in a report or a structural error. |
| E13 | Delay-loaded modules are reported and do not block launch. |

`E2E_PENDING` lines are informative and never count as executed coverage. A passing run does not demonstrate GPU rendering, presentation, audio output, input devices, asynchronous streaming or transactional saves. Interaction uses a scripted file, and saves use exclusive file creation. When one of these services becomes available to guests, add its phase to `scene.c` and an exact check to `check.py`.
