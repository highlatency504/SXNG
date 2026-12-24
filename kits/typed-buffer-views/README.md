# Typed placed buffer views

Build the Windows x64 product workspace in Release and run the fixture against its DLLs with Python 3.13.

```powershell
python -B kits/typed-buffer-views/check.py $release
```

The fixture copies a placed R16_UINT descriptor into a shader-visible table and checks every shader result for a 3,072-element range. A second case starts at element 1 to exercise two-byte alignment. The views cross an XMem page boundary. An overlong view must leave the existing descriptor intact.
