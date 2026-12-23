# AMD Address Library

The AMD Address Library is a dependency of SXNG's CPU-side GFX10 resource layout backend. The files listed below came from [GPUOpen-Drivers/pal](https://github.com/GPUOpen-Drivers/pal/tree/c5e800072a32f68b6ccc4422936d96167c6e0728/src/core/imported/addrlib) at commit `c5e800072a32f68b6ccc4422936d96167c6e0728`, under `src/core/imported/addrlib`. They retain their original notices and are distributed under their MIT license. The program builds the GFX10 backend and its shared core from these files. The inventory records the original upstream file bytes. The local adaptations below identify the modified files and their resulting hashes. There is no source download during the build.

| Upstream relative path | SHA-256 |
| --- | --- |
| `inc/addrinterface.h` | `566a5b9815094818027fc2b8b84382b5fa217310846ea5d0cb855139fd55fae2` |
| `inc/addrtypes.h` | `dce5d018be67d5881ac4c5f974fbed89f9442ded536612a530f9bde01c3b5bc7` |
| `src/addrinterface.cpp` | `2b943ab38fbcef3c906da682e8711e7bfdef7c871e0c02f47130a014f5ee2583` |
| `src/amdgpu_asic_addr.h` | `2648e6ee9ff6645a22181c5814baf2cbd42b4e733eb0a53c2dad561b45f721ad` |
| `src/chip/gfx10/gfx10_gb_reg.h` | `bb6ed3be4c407554def69a6146ca4bfa10df3586ebe29ff5135ef1cd5fba0d5d` |
| `src/core/addrcommon.h` | `92e4654b5834bc4cce9e3e5683a37b622247e21caad5125bd6de120b63fcdf32` |
| `src/core/addrelemlib.cpp` | `dca9db7fec462d094b0996f841592614b9c1ef77907fa1f42b2815ecfbd66c1b` |
| `src/core/addrelemlib.h` | `bdec563f131cf6951210a86586bc4f5eda5a56e1df943fe7c2c7585952c94ab3` |
| `src/core/addrlib.cpp` | `ad80440e01cc5827c33609aa33e4312567317395a0a047551fb7e16884bab345` |
| `src/core/addrlib.h` | `539697734a949f86f2aa14508f0304a66149a87b54a06270af95f2824bdf4434` |
| `src/core/addrlib2.cpp` | `639e5218917e3f1becbe6712c7158c72b70c22934633aa93d6823c79a7357f66` |
| `src/core/addrlib2.h` | `dd3bcc01e1c0055d31b7d73b254c6cdb365acc4c4b1c9eeac483f6812b9f6264` |
| `src/core/addrobject.cpp` | `43603833116041bf5d9d9d0e951defcaab7b6fe2466ed3ed36cb1a9368b6ec65` |
| `src/core/addrobject.h` | `918ea8ab9fe33614f5b3301204ddd55b50abc688be98f616332ce5d276c10342` |
| `src/core/addrswizzler.cpp` | `2500558988ebf04d2980a7e49126704776ceabb069a539c2b3c528f72dbc447f` |
| `src/core/addrswizzler.h` | `61aaa95e4052e36f1604ba442ca16979a66ddd2ae6ba7c1b47abe7f9957b8246` |
| `src/core/coord.cpp` | `c44bd67d76c1766ab04a6ac5bfbc0dc5318feb40dd26dff97f64b2217e9db788` |
| `src/core/coord.h` | `f586f8885f883d68a0bc8e77fabed4a2e9ebb458579f2e3de823a58903ad9c67` |
| `src/gfx10/gfx10addrlib.cpp` | `1783ef59438185ac365aac5f041fcc4d743b84b9374501d723ee833aaf9b0f58` |
| `src/gfx10/gfx10addrlib.h` | `5bd1d35af0cb8f6c218eaf07e0fdbb67beca23b416af67d6643b16ab1e4942bc` |
| `src/gfx10/gfx10SwizzlePattern.h` | `824d2e9ac66061068d5053ef342b6d81247da7ea2dd1dead3224dc27c433afc9` |

## Local adaptations

The upstream headers lack two pieces of the Windows toolchain setup needed by a standalone compiler invocation. SXNG accepts `_MSC_VER` in the existing standard `long long` and `llx/lld` cases in `inc/addrtypes.h`. In `src/core/addrcommon.h` it includes `<intrin.h>` under MSVC and uses the existing `_BitScanForward` branch for x64. The existing precondition requires a nonzero mask, so this also avoids depending on a BMI1 instruction for the forward bit scan. In `src/core/addrswizzler.cpp`, block offsets are widened to `size_t` before shifting. This preserves offsets in 3D slabs larger than 4 GiB. Memory rows and elements use offsets relative to the copy region, so pointer arithmetic stays within the caller’s region even when a mip tail has a nonzero origin. In `src/gfx10/gfx10addrlib.cpp`, the micro-tiled mip byte count is widened before multiplication so a 4 GiB mip is included in the slice size. The swizzle patterns are unchanged. All unlisted vendor files retain their original bytes and notices.

| Adapted path | Local SHA-256 |
| --- | --- |
| `inc/addrtypes.h` | `ea3feff78a861727e4ad1db1a57e90e54beddd428a317bbca9c8b304b211cd95` |
| `src/core/addrcommon.h` | `082c7549a9dcbef38276ac55cb84e38e1a02e4124591ead17819ea91ab5d8b19` |
| `src/core/addrswizzler.cpp` | `0d76719970c32c88ed35d39d8b39ec84e85ff8314f83e98eb9864a97cbac1cda` |
| `src/gfx10/gfx10addrlib.cpp` | `745a0a83c7308dda33a5b9fc37263b302fa7544ef8b24bdff295b7be1eb2f0dd` |
