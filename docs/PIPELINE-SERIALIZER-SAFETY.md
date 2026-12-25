# Safety

The serializer takes a readable D3D12 versioned root descriptor and a writable blob output. The optional error output must be writable and separate from the blob output. Nested arrays must remain valid for the duration of the call. The caller owns any returned COM references. The symbol is resolved in System32 and kept valid for the lifetime of the process.
