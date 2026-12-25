# Guest query heaps

Build the Windows x64 product workspace in Release and run the fixture against its DLLs with Python 3.13.

```powershell
python -B kits/guest-queries/check.py $release
```

The test drives a 2,460-slot guest occlusion heap, compares GPU occlusion results with the exact pixel coverage of the synthetic triangle, and reads empty occlusion, binary occlusion and GPU timestamps. It checks validation, reset, and retention after releasing the heap before submitting its commands.
