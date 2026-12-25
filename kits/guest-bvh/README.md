# Guest acceleration structure bridge

Build the Windows x64 product workspace in Release. The fixture loads the product builder DLL and guest graphics adapter from that output. It requires the Windows SDK shader compiler, Python 3.13 and a device with DirectX Raytracing tier 1.1.

```powershell
python -B kits/guest-bvh/check.py $release
```

The test calls the decorated guest builder exports, checks prebuild sizes before geometry has an address, builds a triangle, clones it and rebuilds the top-level structure from an instance description. A guest shader consumes the top-level acceleration structure view. Two rays must produce the exact hit distance and instance ID or the miss sentinel. The fixture releases the guest buffers before submission, checks that the released address can no longer be bound, and verifies that the previously recorded submission still returns the exact results. A separate invalid batch checks the HRESULT of missing descriptions.
