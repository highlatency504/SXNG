# RDNA 2 operation tables

The operation names and opcode numbers in `src/isa/scalar.rs`, `src/isa/vector.rs` and `src/isa/memory.rs` were extracted from the AMDGPU instruction definitions of the [LLVM Project](https://github.com/llvm/llvm-project/tree/ca7933e47d3a3451d81e72ac174dcb5aa28b59d1/llvm/lib/Target/AMDGPU) at commit `ca7933e47d3a3451d81e72ac174dcb5aa28b59d1` (release 22.1.8), under `llvm/lib/Target/AMDGPU`. LLVM is distributed under the Apache License v2.0 with LLVM Exceptions. [LICENSE-LLVM.txt](LICENSE-LLVM.txt) is the unmodified license file of that release.

| Upstream file | SHA-256 |
| --- | --- |
| `BUFInstructions.td` | `6042381a5dc1fb790c94e710639744ac40b8fe9cb10d5d48903d6a6634e7a08f` |
| `DSInstructions.td` | `00e7c7d9dbd741e2d7171523cf76fe383176d362c8f67a05d1fe09e8f8c16db3` |
| `FLATInstructions.td` | `b82b8ce795cdd8335b56852c51e60826533412a8514dfe452118cdf563371b65` |
| `MIMGInstructions.td` | `6ec4a188b85f5e7874abdd78d4d7e5fa6f584c21321a1ebf295ea37120f373ed` |
| `SIInstructions.td` | `118b1fbd59b0768b8001f5d4401237cd1c46a358c22fe96c7eb3deac63a40922` |
| `SMInstructions.td` | `31be8617c338fe248fe3b0e59b1fe68a919af1eaa60685c9ad3e51902e9cf164` |
| `SOPInstructions.td` | `a63b8ae20e235443dd45b3b962afa58219dd6e78ee2e4ad1bdfb77aec6b712d5` |
| `VOP1Instructions.td` | `df77dbaccbb95c6772a18fdaa9ffcaa48409194ea3da031718a3262ae1fd0b34` |
| `VOP2Instructions.td` | `85d1812ae77f89072b8f76fb7dab246dee367d527faddfc15a2df121930d1ce4` |
| `VOP3Instructions.td` | `67c9ce1b620f0322899baf5ec9b22eb2af6a499895ee0031b9d1f0acfb555eac` |
| `VOP3PInstructions.td` | `313d8cb1dcae705a9a3110ed05a3495f1b67ee9ed9da823abc1ff9c7e9ed4107` |
| `VOPCInstructions.td` | `3672b331d721631effc93999aad281e808b2c9a3fc53c35fb7d153350906289f` |

SXNG selects the operations listed in the tables, uses the names given to the GFX10 encodings and adds its own operand types and traits. No LLVM code is compiled or linked, and the build downloads nothing.

The [lab kit](https://github.com/highlatency504/SXNG/tree/lab/kits/shader-ir) compares every name and number with these files.
