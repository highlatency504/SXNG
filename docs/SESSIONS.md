# Sessions, configuration and cache

A session binds one installation to its persistent space, its effective configuration, the service catalog and a conversion cache. `sxng_engine` implements the modules and `sxng-runner` uses them.

## Decision

The runner received a state directory without an identity. Two installations could share it by mistake, and a title update left no trace. Three keys were considered for the space.

| Key | Effect |
| --- | --- |
| Executable hash | Every title update starts an empty space and loses sight of existing saves. |
| Title identifier | Two installations of one title share saves and cache. |
| Installation GUID | Separates installations and survives updates. The [library](LIBRARY.md) already persists it. |

The installation GUID identifies the space. The SHA-256 of the executable identifies the title build. `--state-dir` keeps its existing behavior for guests that need no installation.

## Installation space

```text
<data>/installations/<guid>/
  installation.json   identity and recorded build
  settings.json       installation settings, optional
  session.lock        exclusion between sessions
  saves/              guest file root
  cache/              data that can be regenerated
  logs/               diagnostics
```

- `InstallationId::parse` accepts a hyphenated GUID in either case and rejects the nil GUID. Directory names use lowercase.
- `InstallationSpace::open` requires an existing data root and creates everything below it. The user chooses the root, so it may be a reparse point. The root is resolved to its canonical directory before preparing the installation. Components managed by SXNG may not be reparse points. Validated directories stay open without delete sharing while the session lives, which prevents renaming them.
- `session.lock` is opened without sharing and lives as long as the space. A second session on the installation receives `SpaceError::Busy`. Windows releases the lock when the process ends, including abnormal termination. The lock is taken before the record is read.
- `installation.json` holds `schemaVersion` 1, `installationId` and `build` with `sha256` and `size`. It is flushed to a temporary file in the same directory and then renamed over the record. An unreadable document, another schema version or another installation is an error, and the file is left unchanged.
- When the build changes, `BuildChange::Updated` carries the previous build and the record is replaced. `saves/`, `settings.json` and `cache/` are not touched. Only the first successful preparation with the new build reports the change. The runner acquires a `PendingInstallationSpace` before reading settings and commits the build record only after the settings are valid. A rejected configuration leaves the previous record intact and allows the next successful preparation to report the change. Library callers use `InstallationSpace::open` for immediate publication.

`saves/` is a root for guest files. Transactional save commits belong to the save service. A moved installation receives a new GUID from the library, and linking it to an existing space is not supported yet.

## Effective configuration

`EffectiveConfig::resolve` runs once when the session opens. It applies the defaults, `settings.json` and the `--set key=value` arguments, in that order. Each `Resolved<T>` keeps the value, its origin (`default`, `installation` or `commandLine`) and the reason for a fallback, if any.

| Key | Type and range | Default | Use |
| --- | --- | --- | --- |
| `cacheMode` | `readWrite`, `readOnly` or `off` | `readWrite` | Access to the conversion cache |
| `sessionTimeoutMs` | Integer from 1,000 to 600,000, or 0 | 8,000 | Total deadline of an EXE guest. With 0 the session lasts until the guest ends |

- `settings.json` contains `schemaVersion` 1 and a `values` object. A value with the wrong type or range keeps the previous layer and records the reason. Unknown keys inside `values` are listed in `ignored`. The last occurrence of a repeated key applies. An unreadable document, another schema version or any other top-level field stops the session, and the file is preserved.
- On the command line, an unknown key, an invalid value or a repeated key is an argument error, reported before any file is touched.

Console profile and GPU capabilities join the configuration with the first component that consumes them.

## Service catalog

`sxng_engine::hle` declares every service with its name, bit, version and the transports that offer it: `module` for the DLL guest and `process` for the EXE guest. The masks negotiated by the [DLL ABI](GUEST-EXECUTION.md) and the [EXE protocol](GUEST-PROTOCOL.md) are derived from the catalog. The diagnostic for a missing service keeps the hexadecimal mask and adds the names known to the catalog.

## Conversion cache

The cache stores results that can be regenerated. A cache failure is reported beside the result and never replaces it.

- **Key.** `CacheKey` combines the conversion domain, its version, the input hash and the relevant options. Raise the version when either the format or the logic that produces the bytes changes. Include the title build only when the output depends on it, so an update reuses conversions with unchanged inputs. A conversion that depends on the host declares adapter, driver and runtime as options. Every field is tagged and length-prefixed before hashing. Option order does not change the key, and a repeated option is an error.
- **Entry.** `cache/v1/<domain>/<hh>/<digest>.bin`, where `hh` is the first two digits of the key digest. The header stores a signature, the container version, the key digest, the payload length and the payload SHA-256. The whole entry is validated before any byte is returned.
- **Publication.** The writer creates an exclusive temporary file in `cache/v1/staging`, writes the full entry and renames it through its own handle without replacing the destination. The first publisher fixes the entry. A writer that loses the race validates the winning entry and returns the bytes of its own conversion.
- **Directory ownership.** Every filesystem operation opens and validates the root, version, domain, shard and staging directories that it uses. It resolves the root by its handle, checks each managed component for reparse points before traversing it and holds the required handles without delete sharing until the operation ends. Invalid directory paths are treated as read misses or reported as failed publications. A missing staging directory between operations likewise yields a failed publication while preserving the converted bytes.
- **Damaged entry.** It is removed through the handle that validated it, which protects an entry published in the meantime. The input is then converted again.
- **Refused entry.** `Cache::discard` removes an intact entry that its consumer cannot use, provided that its payload is still the refused one. The next request converts and publishes again.
- **Concurrency.** Simultaneous requests for a key in one process share a conversion. Different keys proceed in parallel. When a conversion fails or panics, its caller receives the failure and a waiting request takes over. No internal lock is held during conversion or file access. Separate processes may repeat a conversion but never observe a partial entry. A conversion must not request its own key.
- **Modes.** `readOnly` reads and converts without writing or removing files. `off` always converts and does not touch the disk.
- **Leftovers.** Opening in `readWrite` removes ordinary `.tmp` files in the validated staging directory that no process holds open. Other entries are retained.

`Fetched` returns the bytes, their `Source` (`Hit`, `Converted` or `Shared`) and the `Store` outcome. A full disk, denied access or a missing directory appears in `Store::Failed`. If the staging directory cannot be prepared, `Cache::staging_failure` reports the cause and entries can still be read. Entries are not flushed to disk explicitly; validation rejects an entry left incomplete by a power loss.

Publication relies on `SetFileInformationByHandle`. The expected data volume is local NTFS. A size budget, eviction and network volumes are outside the current contract.

## Unsafe boundaries

- `digest::Hasher` owns one CNG hash handle, destroys it once and does not share it between threads. Input lengths are split to fit the 32-bit CNG parameter.
- `cache::directory::final_path` obtains the root path through the open directory handle. The mutable UTF-16 buffer lives through each Windows call; the used length is checked before decoding and a larger buffer is allocated when requested.
- `cache::entry::rename` builds `FILE_RENAME_INFO` in an 8-byte aligned buffer sized for the structure and the full destination name. `FileNameLength` counts bytes and excludes the terminator, which the zeroed buffer provides. Handles outlive every call that uses them.

## Runner commands

```text
sxng-runner session <image> --data-dir <dir> --installation <guid> [--set key=value]... [--input-profile <file>]
sxng-runner run <image> --data-dir <dir> --installation <guid> [--set key=value]... [--input-profile <file>] [--trace]
sxng-runner run <image> --state-dir <dir> [--trace]
sxng-runner link <image>
```

`link` reports [module resolution](GUEST-PROTOCOL.md#module-resolution) and touches no state. `session` prepares the space and reports identity, build, paths, configuration and catalog without executing the image. `run` with an installation uses `saves/` as the guest file root and adds the same `session` object to its report. Reported paths are canonical Windows filesystem paths and can include an extended path prefix. `session.input` reports the effective [input profile](INPUT.md#input-profile), or null, and the key names it ignores. The report schema remains 1 because the fields are optional. The image stays open without write sharing from hashing until the guest ends, so the recorded build is the one that runs.

| Code | Phase | Cause |
| --- | --- | --- |
| 2 | `arguments` | Invalid GUID, key or value |
| 6 | `state` | Inaccessible data directory or rejected installation record |
| 6 | `settings` | Rejected `settings.json` |
| 6 | `input` | Unreadable or invalid input profile, reported before the data directory is touched |
| 13 | `busy` | The installation already has an open session |

See [verification](VERIFICATION.md#sessions-and-cache) for the acceptance cases. State case S13 covers configuration rejection before first publication and during an update, and S14 covers sessions without a deadline. The cache and space cases also verify managed directory containment, preservation of unrelated staging files and lock ownership during pending preparation.
Product CI runs the State suite against the checked-out lab when the session module is present. Integrate the matching laboratory change first so the product check always exercises its session and cache contracts.
