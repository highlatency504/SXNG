# Guest indirect execution

Build the Windows x64 product workspace in Release and run the fixture against its DLLs with Python 3.13.

```powershell
python -B kits/indirect-execution/check.py $release
```

The compute cases write arguments and a counter on a producer queue. A second queue executes with the counter after a fence wait, using both committed buffers and XMem-backed GPU shadows. The fixture calls the Xbox list at slot 61 (byte offset `0x1e8`). A zero counter leaves the output untouched. Invalid offsets and out-of-range arguments are rejected before submission.

The graphics cases draw the same synthetic triangle using Draw, DrawIndexed and DispatchMesh. The normal F05 fixture compares the rendered image byte by byte. The mesh case requires an adapter supporting mesh shaders and DXC. Pass `--dxc` when the compiler is outside the Windows SDK.

The rectangle cases compare indexed and nonindexed indirect draws with the F17 rectangle pixels. With DXC installed, the kit also verifies DXIL vertex, geometry and pixel stages through both pipeline creation routes.
