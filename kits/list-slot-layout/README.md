# Command list and queue method positions

This kit is a CPU-only check of the method positions that a guest uses on D3D12.X command lists and queues. Two layouts are known. Layout 2 inserts two methods into each interface: at slots 59 and 60 of the list, after `EndEvent`, and at slots 14 and 15 of the queue, after `EndEvent`. Every later method moves two slots, so `ExecuteIndirect` is at slot 59 (offset 0x1d8) in layout 1 and at slot 61 (0x1e8) in layout 2. `layouts.json` lists both positions of every known method and the adapter function that implements it.

```powershell
python -B kits/list-slot-layout/check.py
python -B kits/list-slot-layout/check.py --sxng-root ../SXNG --calls <file>
python -B kits/list-slot-layout/check.py --sxng-root ../SXNG --expect-layout 2
```

The unit tests check that the table follows the insertion rule, that the classifier recognises each layout, a mixed table and a misplaced method, and that each synthetic caller reaches the intended methods through a table of its own layout. `--sxng-root` reads the `static VTABLE` blocks of the adapter's command list and queue and reports, for every assigned slot from the insertion point on, which layout it agrees with. It then runs the caller of each layout through the adapter table. `--calls` writes both callers as JSON: method, slot, byte offset and argument shape of every call from the insertion point on, for a native caller or a trace comparison. The kit does not change the adapter.

`--expect-layout` fails when either table uses a different, mixed or misplaced layout. Lab CI requires layout 2 for both interfaces.

## Baseline before the indirect execution fix

| Table | Verdict | Layout 1 caller | Layout 2 caller |
| --- | --- | --- | --- |
| Command list | Mixed: `ExecuteIndirect` at 59 follows layout 1; the pipeline cache action (131), pipeline wait (132) and extended reset (139) follow layout 2. | The pipeline cache action, pipeline wait and extended reset reach unsupported slots. | `ExecuteIndirect` at 61 reaches an unsupported slot. The first inserted method at 59 reaches `ExecuteIndirect` with arguments of another shape. |
| Queue | Layout 2 for all six positioned methods. | Five calls reach unsupported slots and `GetTimestampFrequency` at 16 reaches `Signal`. | All calls reach their methods; the two inserted methods are not implemented. |

The baseline list had mixed positions. After the adapter moved `ExecuteIndirect` to slot 61, the checker classified both tables as layout 2. The [indirect execution kit](../indirect-execution) exercises that call on the GPU. Slots 59 and 60 remain unsupported on the list, as do slots 14 and 15 on the queue.

## Observations that settle the layout

| Observation | Layout 1 | Layout 2 |
| --- | --- | --- |
| Interface requested at device creation | An earlier device interface | The device 11 interface. The adapter already accepts both. |
| A list call whose first argument is a command signature from `CreateCommandSignature`, followed by a 32-bit count, a buffer, a 64-bit offset, an optional count buffer and its offset | Offset 0x1d8 | Offset 0x1e8 |
| The pipeline cache action and pipeline wait, `(flags, control, address, size)` | 0x408 and 0x410 | 0x418 and 0x420 |
| Extended reset | 0x448 | 0x458 |
| Queue `Signal (fence, value)` | 0x70 | 0x80 |
| A call at list offset 0x1d8 without the indirect argument shape | Not expected | The first inserted method |

One guest trace with the device creation interface and the offset of its first indirect execution settles the list. If guests use both device interfaces, the adapter needs a table for each layout and chooses one when the device is created.

## Limits

The argument shapes of the inserted methods are unknown. Methods without an adapter entry keep descriptive names, and the table only lists positions in use. Other console interfaces, such as the copy-engine list, are not covered.
