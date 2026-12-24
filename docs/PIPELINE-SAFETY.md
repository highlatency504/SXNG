# Safety

The caller keeps every input layout array readable and aligned while decoding a pipeline request. Every semantic name in those arrays must point to a readable, NUL-terminated string. Decoding validates counts and copies names into owned storage. The stream decoder returns shader bytecode spans and a root pointer for the caller to validate and consume synchronously. It never dereferences those entries.
