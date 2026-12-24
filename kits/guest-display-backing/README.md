# Guest display backing

Run on Windows x64 with the Release product DLLs and a hardware D3D12 adapter.

```powershell
python -B ./kits/guest-display-backing/check.py ../SXNG/Engine/target/x86_64-pc-windows-msvc/release
```

The generated native guest exports its own XMem allocator. The hook suballocates both surfaces from a 64 MiB pool obtained through XMemAllocDefault. Two display surfaces must use the guest's backing addresses and matching release callbacks. A failed guest allocation returns E_OUTOFMEMORY with a null output. The host-owned display budget remains uncharged for both guest-owned allocations. The pool must be registered as graphics memory and released through the matching default free call. The probe builds and runs in a temporary directory.
