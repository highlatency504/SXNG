# Storage ordering and cancellation

CPU-only checks for the work that waits behind a DirectStorage fence and for exact cancellation. They reuse the ABI bindings and fixtures of the [storage kit](../README.md) and need no GPU.

From the laboratory root:

```powershell
python -B kits/storage/queue-wait/check.py <engine output directory> --repeat 20
```

| Case | Verifies |
| --- | --- |
| Q01 | Bytes are visible when their fence value is signalled, and a stalled read holds every later signal. A model copy queue shows that work captured at submission keeps the earlier bytes, while work captured after the wait reads the completed ones. |
| Q02 | Tag masks select exactly the matching requests, including zero and full-width masks. Requests cancelled before submission leave their destination untouched. |
| Q03 | A cancelled entry keeps its queue position and its slot until earlier entries retire. |
| Q04 | Cancelling a stalled read releases later work without an error record. |
| Q05 | Cancellation affects one queue and only the requests enqueued before it. |
| Q06 | Cancellation keeps recorded failures. A matching invalid request also keeps its failure, because validation finishes when it is enqueued. |
| Q07 | Closing completes cancelled and stalled entries in order. |
| Q08 | Random requests, submissions and concurrent cancellation from files and memory. The seed is reported on failure. |

The public reference does not define the result of cancelling an invalid request; Q06 records the behavior of the adapter. The contract leaves the contents of a cancelled destination undefined. Q02 is stricter because its requests never start. The model in Q01 describes the behavior that a GPU queue needs when it waits on a storage fence. The storage and GPU integration kit verifies the native adapter.
