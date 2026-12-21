#include "lz4f_shim.h"

#include <string.h>

#include "lz4.h"
#include "lz4frame.h"

/* An empty Rust slice may carry a dangling pointer, and liblz4 does pointer arithmetic (end - start) on its buffers
   even at length 0. A zero-length buffer is therefore passed as the address of this byte, which is never read or
   written (length 0). */
static unsigned char empty_byte = 0;

/* Pack's frame settings (Note PO): level 10 with favorDecSpeed, max 64 KB blocks, auto-flush; no checksums, content
   size or dict id. Blocks are linked unless `independent` is nonzero. */
static LZ4F_preferences_t pack_prefs(int independent) {
    LZ4F_preferences_t p;
    memset(&p, 0, sizeof p);
    p.frameInfo.blockSizeID = LZ4F_max64KB;
    p.frameInfo.blockMode = independent ? LZ4F_blockIndependent : LZ4F_blockLinked;
    p.compressionLevel = 10;
    p.autoFlush = 1;
    p.favorDecSpeed = 1;
    return p;
}

unsigned lz4f_shim_version(void) { return (unsigned)LZ4_versionNumber(); }

size_t lz4f_shim_bound(size_t n, int independent) {
    LZ4F_preferences_t p = pack_prefs(independent);
    return LZ4F_compressFrameBound(n, &p);
}

int lz4f_shim_compress(const void* src, size_t n, int independent, void* dst, size_t cap, size_t* written, const char** err) {
    LZ4F_preferences_t p = pack_prefs(independent);
    if (n == 0) src = &empty_byte;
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
    if (*src_len == 0) src = &empty_byte;
    if (*dst_len == 0) dst = &empty_byte;
    size_t r = LZ4F_decompress((LZ4F_dctx*)dctx, dst, dst_len, src, src_len, NULL);
    if (LZ4F_isError(r)) {
        *err = LZ4F_getErrorName(r);
        return -1;
    }
    return r == 0 ? 0 : 1;
}
