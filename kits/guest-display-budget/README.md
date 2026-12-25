# Guest display budget

Use the Windows x64 Release product DLLs and a hardware D3D12 adapter.

```powershell
python -B ./kits/guest-display-budget/check.py ../SXNG/Engine/target/x86_64-pc-windows-msvc/release
```

The synthetic guest cases use the D3D12.X device and resource entry points. They verify the XG footprint of two display surfaces, exclusion of ordinary textures, failure atomicity, release at the last guest reference, replacement with a different extent, concurrent admission and separate device capacity. An unconfigured device still creates display resources through the existing path.
