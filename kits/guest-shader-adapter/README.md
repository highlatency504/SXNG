# Native guest shader adapter

Run from the lab checkout with a Windows x64 D3D12 adapter supporting shader model 6.6 and wave sizes 32 and 64.

```powershell
./kits/guest-shader-adapter/check.ps1 -SxngRoot ../SXNG
```

The kit assembles synthetic guest programs and calls the normal guest device and command-list ABI. Compute writes are checked for both wave sizes, including pipeline-owned program data, root constants, a bound UAV and guest references released before submission. The compute cases also use a root signature declaring direct heap indexing with shaders whose translated interface uses explicit root bindings. The graphics case creates a vertex and pixel pipeline, supplies pixel constants and verifies every pixel of a 64 by 40 render target. A corrupted native shader index verifies the failed creation result and null output.

The packed sampler case reads a two-column floating-point texture with red values 0 and 1. At normalized coordinates `(0.625, 0.25)`, point and linear filtering must return exactly 1 and 0.75. A point sample at `(-0.25, 0.25)` must return the white border value of 1. The test binds only a resource heap and reads all three results from the UAV after GPU completion.

The output of each assembled fixture stays in a temporary directory for the run. Product and generator build caches are reused.
