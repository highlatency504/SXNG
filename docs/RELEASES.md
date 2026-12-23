# Release checklist

- Build the intended Windows x64 configuration using pinned dependencies and the recorded revision.
- Verify the relevant guest, graphics, library and metadata suites. Record platform requirements and known limitations.
- Package only the intended executable, adapters, runtime dependencies and required notices. Check the actual package against the [third-party inventory](../THIRD-PARTY.md).
- Validate startup and supported capabilities in a clean environment with synthetic test input.
- Publish version, build identity, release notes, requirements, package hashes and documented known limitations.

Keep generated test binaries, user files, private paths, diagnostic dumps and unrelated artifacts outside the release.
