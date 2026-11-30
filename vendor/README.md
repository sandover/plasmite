# Vendored dependencies

Plasmite builds these source snapshots directly from the repository.

## yyjson

Plasmite uses yyjson to parse message JSON into immutable documents. The
source and header in `vendor/yyjson/` report version 0.12.0. These files
and their MIT license match the copies in the former Lite3 dependency,
which Plasmite took from fastserial/lite3 commit
`5993de835c6ed987a91f9cb19dd643627d08d3cf` from November 20, 2026.

Check the source, header and license against `vendor/yyjson.sha256`
without network access.

```bash
just verify-yyjson
```

When updating the snapshot, record the exact source revision here, update
all three checksums and review the source and license diff. Run
`just check` and run `just test-json-sanitizers` on Linux with Clang.
