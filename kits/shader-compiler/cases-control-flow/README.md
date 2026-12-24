# Control-flow cases

`control_flow.rs` adds the `control-flow` case group to the shader compiler kit. It builds compute shaders with the compiler's block, branch, jump and phi interface, executes them on the selected adapter and compares every thread with a CPU oracle. It also checks that invalid control flow is rejected with the documented error kind.

Register it in `src/cases.rs`:

```rust
#[path = "../cases-control-flow/control_flow.rs"]
pub mod control_flow;
```

and add `("control-flow", control_flow::run)` to `ALL`.

| Group | Workload | Acceptance |
| --- | --- | --- |
| Diagnostics | An irreducible cycle, a predecessor of the entry block, a phi without an edge, a phi with a float source, a use outside the dominating block, a block without terminator, a jump to an unknown block and an integer branch condition. | Compilation fails with `IrreducibleControlFlow`, `EntryPredecessor`, `PhiMismatch`, a type or phi mismatch, `UndominatedUse`, `MissingTerminator`, `UnknownBlock` and a `TypeMismatch` that expects `Bool`. |
| Branches | A divergent diamond, two nested levels of divergent branches, a branch whose two edges reach one block, a uniform branch and an unreachable block. | Four values per thread match the oracle. |
| Loops | A counted loop with a divergent and zero trip count, two nested loops and a loop with three exits merged by one phi. | Four values per thread match the oracle. |
| Limits | Sixteen nested branches, 32 consecutive diamonds, a chain of 300 blocks and a loop of 4,096 iterations. | Four values per thread match the oracle. |

Every case uses 64 threads with inputs derived from the thread index.
