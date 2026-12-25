# Guest indirect command signatures

Build the Windows x64 product workspace in Release and run the fixture against its DLLs with Python 3.13 and a mesh-shader capable adapter.

```powershell
python -B kits/guest-indirect/check.py $release
```

The cases create native single-action Draw, DrawIndexed, Dispatch, DispatchMesh and guest single-pass dispatch signatures and verify their guest COM identity and device ownership. Malformed strides, node masks, unsupported argument combinations and unknown interfaces must clear the output.
