/* Thin C layer over liblz4's frame API, so Rust never mirrors a liblz4 struct. */
#ifndef LZ4F_SHIM_H
#define LZ4F_SHIM_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* LZ4_versionNumber() */
unsigned lz4f_shim_version(void);
/* LZ4F_compressFrameBound at the fixed prefs (level 10, favorDecSpeed, 64 KB blocks, auto-flush, no checksums); blocks linked, or
   independent when `independent` is nonzero. */
size_t lz4f_shim_bound(size_t n, int independent);
/* One frame at those prefs. 0 = ok and *written set; nonzero = error, *err = LZ4F_getErrorName text (static). */
int lz4f_shim_compress(const void* src, size_t n, int independent, void* dst, size_t cap, size_t* written, const char** err);
/* NULL on allocation failure. */
void* lz4f_shim_dctx_new(void);
void lz4f_shim_dctx_free(void* dctx);
/* One LZ4F_decompress call. In: *src_len, *dst_len = sizes offered. Out: bytes consumed / produced.
   Returns 0 = frame complete, 1 = frame not complete (more input or more output wanted), -1 = error (*err set). */
int lz4f_shim_decompress_step(void* dctx, const void* src, size_t* src_len, void* dst, size_t* dst_len, const char** err);

#ifdef __cplusplus
}
#endif

#endif
