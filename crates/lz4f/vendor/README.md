# Vendored liblz4

- Upstream: https://github.com/lz4/lz4/releases/tag/v1.11.1 (`lz4-1.11.1.tar.gz`, SHA-256 `683fed08a844ad012196381e40badf80c0bbe4962959761416d41c9e67d77ec7`).
- Files taken from the tarball's `lib/`, into `liblz4/`: `lz4.c`, `lz4.h`, `lz4hc.c`, `lz4hc.h`, `lz4frame.c`, `lz4frame.h`, `lz4frame_static.h`, `xxhash.c`, `xxhash.h`, `LICENSE` (BSD-2-Clause). Not taken: `lz4file.*`, the Makefile, `.rc.in`, `.pc.in`.
- Unmodified. `SHA256SUMS` lists each file's hash and `tests/vendor_manifest.rs` checks it.
