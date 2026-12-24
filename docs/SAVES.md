# Transactional saves

`sxng-saves` stores the save containers of one session root. A container is a named set of blobs, and every commit publishes a complete new revision of it. The crate is independent of the runner and of the installation identity: the caller supplies the root directory. The guest ABI does not expose this store yet.

## API

| Operation | Contract |
| --- | --- |
| `SaveStore::open(root)` | Requires an existing root and takes exclusive ownership of its store. A second owner receives `Busy` until the first closes or its process ends. |
| `Update::put`, `Update::delete` | Collect changes in memory. The last change to a blob applies. Deleting an absent blob has no effect. |
| `commit(container, &update)` | Applies all changes to the newest intact revision or none of them. The update is borrowed, so a failed commit can be retried with the same value. |
| `load(container)` | Returns the newest intact revision, or `None` when the container has none. |
| `remove(container)` | Removes the container in one step and reports whether it existed. |
| `containers()` | Lists containers with at least one revision. |

One store can be shared between threads. Its operations run one at a time, so concurrent updates to a container are all applied.

Container and blob names have 1 to 64 UTF-8 bytes without NUL and are case-sensitive. A container holds at most 1,024 blobs and 64 MiB of blob data. These are limits of this implementation.

## Files

```text
<root>/.containers/
  store.lock
  c-<name>/
    0000000000000007.save
    0000000000000008.save
```

Lowercase ASCII letters, digits, `-` and `_` keep their form in a directory name. Any other byte becomes `%` and two hexadecimal digits, so a name cannot leave the store, collide by case or match a device. [Guest session files](GUEST-EXECUTION.md#session-files) must start with an alphanumeric character and cannot reach `.containers`.

A revision file contains the following fields. Integers are little-endian u32.

| Field | Content |
| --- | --- |
| Signature | `SXNGSAVE` |
| Version | 1 |
| Blob count | Number of entries |
| Entries | Name length, data length, name and data; written in name order |
| Digest | SHA-256 of all preceding bytes |

Later format versions must keep the signature, the version position and the final digest, which lets an older build distinguish a newer format from damage.

## Commit and recovery

- **Publication.** The new revision is written to `pending.tmp` in the container directory, flushed and renamed to a revision number above every existing one. Committed files are never modified in place. An error at any of these steps leaves the previous revisions unchanged.
- **Retention.** After publication, the new revision and the one it was based on remain. Others are removed. A failure to remove them does not fail the commit, and the next commit tries again.
- **Damage.** `load` validates the whole file. If the newest revision is damaged, it returns the previous one and reports the skipped number in `damaged`. The damaged file stays in place until the next successful commit, which reports it too.
- **No intact revision.** `load` and `commit` return `Damaged` and preserve the files. The caller decides whether to remove the container.
- **Read failure.** A file that cannot be read is an `Io` error. It is not treated as damage, because falling back could discard newer data.
- **Newer format.** `load` and `commit` return `Unsupported` and preserve the files.
- **Interruption.** A leftover `pending.tmp` is ignored by `load` and replaced by the next commit. An interrupted removal finishes the next time the store opens.

The root, the store and the container in use are held open without delete sharing. Reparse points in place of any of them, or of a revision file, are rejected.

The flush precedes the rename. After a power loss, the last commit may be absent while the previous revision remains. Network volumes and file systems other than NTFS are outside the current contract.

## Unsafe boundary

The digest uses one `BCryptHash` call. The input slice, its checked 32-bit length and the 32-byte output outlive the call.

## Verification

Run the lab [saves kit](https://github.com/highlatency504/SXNG/tree/lab/kits/saves) from the product root with Python 3 and the pinned Rust toolchain:

```powershell
python -B "$env:SXNG_LAB_ROOT/kits/saves/check.py" --engine Engine
```

The kit builds a small driver against the crate and checks the files with an independent encoder.

| Area | Expected result |
| --- | --- |
| Reload | Another process reads the exact committed bytes, and the file matches the format above. |
| Failed write | Denied access, a blocked temporary file and exceeded limits preserve the committed revision; the same update then succeeds. |
| Recovery | Every truncation and a changed bit in every byte select the previous revision. Unreadable and newer files are preserved. |
| Interruption | Terminated writers leave a coherent revision that is no older than the last acknowledged one. |
| Isolation | Two roots stay independent, a second owner is refused, and source files and link targets are unchanged. |
