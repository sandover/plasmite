# Vendored dependencies

Plasmite builds these source snapshots directly from the repository.

## yyjson

Plasmite uses yyjson to parse message JSON into immutable documents. The
source and header in `vendor/yyjson/` report version 0.12.0. The original files
and their MIT license came from the former Lite3 dependency,
which Plasmite took from fastserial/lite3 commit
`5993de835c6ed987a91f9cb19dd643627d08d3cf` from November 20, 2026.

We applied the six container-length casts from upstream
[68b270c](https://github.com/ibireme/yyjson/commit/68b270cb9df35e6ae0fed69f83b40bbc9e2ae498).
They preserve large array and object lengths on 32-bit targets, including
WebAssembly. Plasmite does not use the mutable copying functions from the
rest of that patch. Run `node bindings/node/scripts/check_large_arrays.js`
after rebuilding the portable module. This check needs about 1 GiB of RAM.

Check the source, header and license against `vendor/yyjson.sha256`
without network access.

```bash
just verify-yyjson
```

When updating the snapshot, record the exact source revision here, update
all three checksums and review the source and license diff. Run
`just check` and run `just test-json-sanitizers` on Linux with Clang.
