#include "lz4f_shim.h"

#include <string.h>

#include "lz4.h"
#include "lz4frame.h"

/* HC9 frame settings: level 9, max 64 KB blocks, linked, auto-flush; no checksums, content size or dict id. */
static LZ4F_preferences_t hc9_prefs(void) {
    LZ4F_preferences_t p;
    memset(&p, 0, sizeof p);
    p.frameInfo.blockSizeID = LZ4F_max64KB;
    p.frameInfo.blockMode = LZ4F_blockLinked;
    p.compressionLevel = 9;
    p.autoFlush = 1;
    p.favorDecSpeed = 0;
    return p;
}

unsigned lz4f_shim_version(void) { return (unsigned)LZ4_versionNumber(); }

size_t lz4f_shim_bound(size_t n) {
    LZ4F_preferences_t p = hc9_prefs();
    return LZ4F_compressFrameBound(n, &p);
}

int lz4f_shim_compress(const void* src, size_t n, void* dst, size_t cap, size_t* written, const char** err) {
    LZ4F_preferences_t p = hc9_prefs();
    size_t r = LZ4F_compressFrame(dst, cap, src, n, &p);
    if (LZ4F_isError(r)) {
        *err = LZ4F_getErrorName(r);
        return 1;
    }
    *written = r;
    return 0;
}

void* lz4f_shim_dctx_new(void) {
    LZ4F_dctx* d = NULL;
    size_t r = LZ4F_createDecompressionContext(&d, LZ4F_VERSION);
    if (LZ4F_isError(r)) return NULL;
    return d;
}

void lz4f_shim_dctx_free(void* dctx) {
    if (dctx) LZ4F_freeDecompressionContext((LZ4F_dctx*)dctx);
}

int lz4f_shim_decompress_step(void* dctx, const void* src, size_t* src_len, void* dst, size_t* dst_len, const char** err) {
    size_t r = LZ4F_decompress((LZ4F_dctx*)dctx, dst, dst_len, src, src_len, NULL);
    if (LZ4F_isError(r)) {
        *err = LZ4F_getErrorName(r);
        return -1;
    }
    return r == 0 ? 0 : 1;
}
