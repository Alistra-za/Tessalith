// C ABI over bc7e (ISPC) and ISPC Texture Compressor for the sdc encoders-sys crate.
// Parameter structs stay on the C++ side; the one ISPC struct Rust mirrors is the BC6H refine's per-block probe
// (bc6h_refine_probe), whose layout both sides assert.
// Modified by Tessalith since 2026-10-09.
// Copyright (C) 2026 Tessalith contributors
// SPDX-License-Identifier: GPL-3.0-or-later
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include "encoders_ispc.h"
#include "ispc_texcomp.h"

// CompressBlocksBC6H and the per-target BC6H entry points pass Intel's C++ structs where ISPC declares its own.
#define SDC_SAME_FIELD(T, f) static_assert(offsetof(T, f) == offsetof(ispc::T, f), #T "::" #f " differs from ISPC's")
static_assert(sizeof(rgba_surface) == sizeof(ispc::rgba_surface), "rgba_surface differs from ISPC's");
SDC_SAME_FIELD(rgba_surface, ptr);
SDC_SAME_FIELD(rgba_surface, width);
SDC_SAME_FIELD(rgba_surface, height);
SDC_SAME_FIELD(rgba_surface, stride);
static_assert(sizeof(bc6h_enc_settings) == sizeof(ispc::bc6h_enc_settings), "bc6h_enc_settings differs from ISPC's");
SDC_SAME_FIELD(bc6h_enc_settings, slow_mode);
SDC_SAME_FIELD(bc6h_enc_settings, fast_mode);
SDC_SAME_FIELD(bc6h_enc_settings, refineIterations_1p);
SDC_SAME_FIELD(bc6h_enc_settings, refineIterations_2p);
SDC_SAME_FIELD(bc6h_enc_settings, fastSkipTreshold);
#undef SDC_SAME_FIELD

// The BC6H refine's per-block probe (kernel.ispc, BC6H Max refine) is mirrored by encoders_sys::Bc6hRefineProbe:
// 112 bytes (hand value), no implicit padding.
static_assert(sizeof(ispc::bc6h_refine_probe) == 112, "bc6h_refine_probe differs from the Rust mirror");
static_assert(offsetof(ispc::bc6h_refine_probe, value_err) == 0, "bc6h_refine_probe::value_err moved");
static_assert(offsetof(ispc::bc6h_refine_probe, hdr_err) == 16, "bc6h_refine_probe::hdr_err moved");
static_assert(offsetof(ispc::bc6h_refine_probe, floor) == 24, "bc6h_refine_probe::floor moved");
static_assert(offsetof(ispc::bc6h_refine_probe, max_floor) == 88, "bc6h_refine_probe::max_floor moved");
static_assert(offsetof(ispc::bc6h_refine_probe, status) == 92, "bc6h_refine_probe::status moved");
static_assert(offsetof(ispc::bc6h_refine_probe, repacked) == 96, "bc6h_refine_probe::repacked moved");

////////////////////////////////////////////////////////////////////////////////
// Copyright (c) 2016-2019, Intel Corporation
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to
// deal in the Software without restriction, including without limitation the
// rights to use, copy, modify, merge, publish, distribute, sublicense, and/or
// sell copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS
// IN THE SOFTWARE.
////////////////////////////////////////////////////////////////////////////////
// Moved unchanged by Tessalith from ISPC Texture Compressor's ispc_texcomp.cpp (79ddbc9, README-VENDOR.md):
// the BC6H profile builders (since reduced to the three levels in use) and CompressBlocksBC6H, with C linkage from ispc_texcomp.h.

void GetProfile_bc6h_veryfast(bc6h_enc_settings* settings)
{
    settings->slow_mode = false;
    settings->fast_mode = true;
    settings->fastSkipTreshold = 0;
    settings->refineIterations_1p = 0;
    settings->refineIterations_2p = 0;
}

void GetProfile_bc6h_basic(bc6h_enc_settings* settings)
{
    settings->slow_mode = false;
    settings->fast_mode = false;
    settings->fastSkipTreshold = 4;
    settings->refineIterations_1p = 2;
    settings->refineIterations_2p = 2;
}

void GetProfile_bc6h_veryslow(bc6h_enc_settings* settings)
{
    settings->slow_mode = true;
    settings->fast_mode = false;
    settings->fastSkipTreshold = 32;
    settings->refineIterations_1p = 2;
    settings->refineIterations_2p = 2;
}

void CompressBlocksBC6H(const rgba_surface* src, uint8_t* dst, bc6h_enc_settings* settings)
{
    ispc::CompressBlocksBC6H_ispc((ispc::rgba_surface*)src, dst, (ispc::bc6h_enc_settings*)settings);
}

namespace {
ispc::bc7e_compress_block_params g_bc7[8][2][2];  // [level 0 ultrafast, 3 basic, 5 veryslow, 6 slowest, 7 sdc_max; 1, 2 and 4 are unused numbers][perceptual][exact_opaque]
// Cache the settings by physical BC6H level so encodes can reuse them.
bc6h_enc_settings g_bc6[8];
// Which slots sdc_init filled. The numbers of removed levels (BC7 1, 2, 4; BC6H 1, 3) are never filled, and an
// encode asked for one aborts instead of running on zeroed settings.
bool g_bc7_ready[8];
bool g_bc6_ready[8];

// False for a number no level has.
bool init_bc7_level(ispc::bc7e_compress_block_params* p, int level, bool perceptual) {
    switch (level) {
    case 0: ispc::bc7e_compress_block_params_init_ultrafast(p, perceptual); return true;
    case 3: ispc::bc7e_compress_block_params_init_basic(p, perceptual); return true;
    case 5: ispc::bc7e_compress_block_params_init_veryslow(p, perceptual); return true;
    case 6: ispc::bc7e_compress_block_params_init_slowest(p, perceptual); return true;
    case 7: ispc::bc7e_compress_block_params_init_sdc_max(p, perceptual); return true;
    default: return false;
    }
}

const ispc::bc7e_compress_block_params& bc7_params(int level, int perceptual, int exact) {
    if (level < 0 || level >= 8 || !g_bc7_ready[level]) std::abort();
    return g_bc7[level][perceptual ? 1 : 0][exact ? 1 : 0];
}

bc6h_enc_settings* bc6_settings(int level) {
    if (level < 0 || level >= 8 || !g_bc6_ready[level]) std::abort();
    return &g_bc6[level];
}
}  // namespace

extern "C" {

// ISPC's per-target entry points behind the dispatcher. Each target has its own lookup tables, which the
// dispatcher's bc7e_compress_block_init fills only for the target it picks.
#define SDC_BC7E_TARGET(t) \
    void bc7e_compress_block_init_##t(); \
    void bc7e_compress_blocks_##t(uint32_t, uint64_t*, const uint32_t*, const ispc::bc7e_compress_block_params*); \
    void bc7e_compress_blocks_weighted_##t(uint32_t, uint64_t*, const uint32_t*, const ispc::bc7e_compress_block_params*, \
                                           const uint32_t*);
SDC_BC7E_TARGET(sse2)
SDC_BC7E_TARGET(avx2)

// The texture compressor's per-target BC6H kernels, which CompressBlocksBC6H above reaches through the dispatcher
// with the same two structs. They need no init.
#define SDC_BC6H_TARGET(t) void CompressBlocksBC6H_ispc_##t(rgba_surface*, uint8_t*, bc6h_enc_settings*);
SDC_BC6H_TARGET(sse2)
SDC_BC6H_TARGET(avx2)

// The BC6H refine's per-target metric probe and refine (no init).
#define SDC_BC6R_TARGET(t) \
    void ProbeMetricBC6H_ispc_##t(ispc::rgba_surface*, const uint16_t*, const float*, const double*, const uint16_t*, \
                                  float, int64_t, ispc::bc6h_refine_probe*); \
    void RefineBlocksBC6H_ispc_##t(ispc::rgba_surface*, uint8_t*, const uint8_t*, bool, const float*, const double*, \
                                   const uint16_t*, float, int32_t, int64_t, ispc::bc6h_refine_probe*, uint64_t*);
SDC_BC6R_TARGET(sse2)
SDC_BC6R_TARGET(avx2)

// Must run exactly once (Rust guards it with Once): it writes the global parameter tables.
void sdc_init() {
    ispc::bc7e_compress_block_init();
    for (int l = 0; l < 8; l++) {
        for (int s = 0; s < 2; s++)
            for (int e = 0; e < 2; e++) {
                ispc::bc7e_compress_block_params* p = &g_bc7[l][s][e];
                std::memset(p, 0, sizeof(*p));  // rdo_bc_encoder.cpp does the same before init
                if (!init_bc7_level(p, l, s != 0)) continue;
                g_bc7_ready[l] = true;
                // Exact opaque is the channel guard's alpha, bit 3 of the exact-constants mask (patch 0005, Note LR);
                // the kernel reads m_exact_opaque_alpha nowhere since.
                p->m_exact_mask = (e != 0) ? 8u : 0u;
            }
    }
    GetProfile_bc6h_veryfast(&g_bc6[0]);
    GetProfile_bc6h_basic(&g_bc6[2]);
    GetProfile_bc6h_veryslow(&g_bc6[4]);
    // Peak-preserving mode (kernel.ispc sdc patch 0001): veryslow with fast_mode also set, which turns it on.
    GetProfile_bc6h_veryslow(&g_bc6[5]);
    g_bc6[5].fast_mode = true;
    // Value-domain metric (kernel.ispc sdc patch 0008): veryslow with bit 17 of fastSkipTreshold, which the kernel
    // masks off before it reads the threshold.
    GetProfile_bc6h_veryslow(&g_bc6[6]);
    g_bc6[6].fastSkipTreshold |= 0x20000;
    // L7 NEIGH (kernel.ispc patch 0009): veryslow_value with bit 23 of fastSkipTreshold.
    g_bc6[7] = g_bc6[6];
    g_bc6[7].fastSkipTreshold |= 0x800000;
    for (int l : {0, 2, 4, 5, 6, 7}) g_bc6_ready[l] = true;
}

// `target` < 0 lets ISPC dispatch on the CPU; 0 forces the sse2 and 3 the avx2 code path (BC7 and BC6H alike). The
// numbers are `IspcTarget`'s; 1 and 2 (sse4, avx) were dropped by Note JB and fall to the dispatcher. The caller
// checks the CPU supports the target and never forces the one the dispatcher uses, so the per-target init below
// never rewrites tables a dispatched encode is reading. A null `w` encodes with `p`'s weights; otherwise `w` holds four
// linear weights per block and the call goes to the per-block entry (bc7e-r1).
static void bc7e_blocks_on(int target, uint32_t n, uint64_t* blocks, const uint32_t* px,
                           const ispc::bc7e_compress_block_params* p, const uint32_t* w = nullptr) {
    static std::once_flag inited[4];
    switch (target) {
    case 0:
        std::call_once(inited[0], bc7e_compress_block_init_sse2);
        if (w) bc7e_compress_blocks_weighted_sse2(n, blocks, px, p, w);
        else bc7e_compress_blocks_sse2(n, blocks, px, p);
        break;
    case 3:
        std::call_once(inited[3], bc7e_compress_block_init_avx2);
        if (w) bc7e_compress_blocks_weighted_avx2(n, blocks, px, p, w);
        else bc7e_compress_blocks_avx2(n, blocks, px, p);
        break;
    default:
        if (w) ispc::bc7e_compress_blocks_weighted(n, blocks, px, p, w);
        else ispc::bc7e_compress_blocks(n, blocks, px, p);
        break;
    }
}

void sdc_bc7e_compress(uint32_t n, uint64_t* blocks, const uint32_t* px, int level, int perceptual, int exact,
                       int target) {
    bc7e_blocks_on(target, n, blocks, px, &bc7_params(level, perceptual, exact));
}

// For the BC7 tuning study (docs/research/bc7e-tuning.md) and the engine's `encoder.bc7_weights` call: the level's parameters with some fields overridden. A negative
// override keeps the level's value. `t` is 16 ints: partitions_to_try (modes 0/1/3, 2 and 7 together),
// uber_level, refinement_passes, pbit_search, weights r g b a, max_partitions for modes 1/3/7, mode 0, mode 2,
// then the patch-0002 flags endpoint_search and refine_partitions, the bc7e-r2 flag signed_partitions (13), the flat tolerance as f32 bits (14)
// and the exact-constants channel mask (15) (patch 0005, Note LR). Every finite tolerance at or above 0 has a
// non-negative bit pattern, so -1 still keeps the level's value.
static void apply_tune(ispc::bc7e_compress_block_params& p, const int32_t* t) {
    if (t[0] >= 0) {
        p.m_opaque_settings.m_max_mode13_partitions_to_try = t[0];
        p.m_opaque_settings.m_max_mode0_partitions_to_try = t[0];
        p.m_opaque_settings.m_max_mode2_partitions_to_try = t[0];
        p.m_alpha_settings.m_max_mode7_partitions_to_try = t[0];
    }
    if (t[1] >= 0) p.m_uber_level = t[1];
    if (t[2] >= 0) p.m_refinement_passes = t[2];
    if (t[3] >= 0) p.m_pbit_search = t[3] != 0;
    if (t[8] >= 0) {
        p.m_max_partitions_mode[1] = t[8];
        p.m_max_partitions_mode[3] = t[8];
        p.m_max_partitions_mode[7] = t[8];
    }
    if (t[9] >= 0) p.m_max_partitions_mode[0] = t[9];
    if (t[10] >= 0) p.m_max_partitions_mode[2] = t[10];
    if (t[11] >= 0) p.m_endpoint_search = t[11] != 0;
    if (t[12] >= 0) p.m_refine_partitions = t[12] != 0;
    if (t[13] >= 0) p.m_signed_partitions = t[13] != 0;
    if (t[14] >= 0) std::memcpy(&p.m_flat_tolerance, &t[14], 4);
    // The tune's mask is R, G and B; A (bit 3) stays the table's, so a tune never clears exact opaque.
    if (t[15] >= 0) p.m_exact_mask = (p.m_exact_mask & 8u) | static_cast<uint32_t>(t[15]);
}

void sdc_bc7e_compress_tuned(uint32_t n, uint64_t* blocks, const uint32_t* px, int level, int perceptual, int exact,
                             const int32_t* t, int target) {
    ispc::bc7e_compress_block_params p = bc7_params(level, perceptual, exact);
    apply_tune(p, t);
    for (int c = 0; c < 4; c++)
        if (t[4 + c] >= 0) p.m_weights[c] = t[4 + c];
    bc7e_blocks_on(target, n, blocks, px, &p);
}

// sdc_bc7e_compress_tuned, linear, with one weight tuple per block (bc7e-r1): `w` holds 4 x n weights (R, G, B, A of
// block 0, then block 1, ...), each 1 to 65535, which the kernel reads in place of the level's. Slots 4-7 of `t` are
// not read.
void sdc_bc7e_compress_weighted(uint32_t n, uint64_t* blocks, const uint32_t* px, int level, int exact,
                                const int32_t* t, const uint32_t* w, int target) {
    ispc::bc7e_compress_block_params p = bc7_params(level, 0, exact);
    apply_tune(p, t);
    bc7e_blocks_on(target, n, blocks, px, &p, w);
}

// The level's flat tolerance (patch 0005 Q2t), so a test can pin the Rust constants against the kernel's default.
float sdc_bc7e_level_flat_tolerance(int level, int perceptual, int exact) {
    return bc7_params(level, perceptual, exact).m_flat_tolerance;
}

void sdc_bc6h_compress(const uint16_t* rgba16f, int32_t width, int32_t rows, int32_t stride_bytes, uint8_t* dst, int level,
                       int target) {
    rgba_surface s;
    s.ptr = reinterpret_cast<uint8_t*>(const_cast<uint16_t*>(rgba16f));
    s.width = width;
    s.height = rows;
    s.stride = stride_bytes;
    switch (target) {
    case 0: CompressBlocksBC6H_ispc_sse2(&s, dst, bc6_settings(level)); break;
    case 3: CompressBlocksBC6H_ispc_avx2(&s, dst, bc6_settings(level)); break;
    default: CompressBlocksBC6H(&s, dst, bc6_settings(level)); break;
    }
}

// The BC6H refine's metric probe over one 4-row band (`target` as above): per block the value error of `value_src`
// against `dec` (skipped when `value_src` is null), the HDR error of the band's halves against `dec` through `tones`
// (skipped when `tones` is null) and the guard floors of `dec` for `qmask` and `mip_peak`.
void sdc_bc6h_probe_metric(const uint16_t* rgba16f, int32_t width, int32_t stride_bytes, const uint16_t* dec,
                           const float* value_src, const double* tones, const uint16_t* qmask, float mip_peak,
                           int64_t fp_barrier, ispc::bc6h_refine_probe* out, int target) {
    ispc::rgba_surface s;
    s.ptr = reinterpret_cast<uint8_t*>(const_cast<uint16_t*>(rgba16f));
    s.width = width;
    s.height = 4;
    s.stride = stride_bytes;
    switch (target) {
    case 0: ProbeMetricBC6H_ispc_sse2(&s, dec, value_src, tones, qmask, mip_peak, fp_barrier, out); break;
    case 3: ProbeMetricBC6H_ispc_avx2(&s, dec, value_src, tones, qmask, mip_peak, fp_barrier, out); break;
    default: ispc::ProbeMetricBC6H_ispc(&s, dec, value_src, tones, qmask, mip_peak, fp_barrier, out); break;
    }
}

// The BC6H Max refine over one 4-row band (`target` as above), `blocks` rewritten in place. `flags` holds one byte per
// block; the value route (`peak` 0) reads `value_src`, the peak route `tones` and `qmask`; the others may be null, and so
// may `probe`. `scratch`: 80 words per block when `items` has a bit the route reads (0x18 value, 0x1A peak), else null.
void sdc_bc6h_refine(const uint16_t* rgba16f, int32_t width, int32_t stride_bytes, uint8_t* blocks, const uint8_t* flags,
                     int peak, const float* value_src, const double* tones, const uint16_t* qmask, float mip_peak,
                     int items, int64_t fp_barrier, ispc::bc6h_refine_probe* probe, uint64_t* scratch,
                     int target) {
    ispc::rgba_surface s;
    s.ptr = reinterpret_cast<uint8_t*>(const_cast<uint16_t*>(rgba16f));
    s.width = width;
    s.height = 4;
    s.stride = stride_bytes;
    const bool p = peak != 0;
    switch (target) {
    case 0:
        RefineBlocksBC6H_ispc_sse2(&s, blocks, flags, p, value_src, tones, qmask, mip_peak, items, fp_barrier, probe,
                                   scratch);
        break;
    case 3:
        RefineBlocksBC6H_ispc_avx2(&s, blocks, flags, p, value_src, tones, qmask, mip_peak, items, fp_barrier, probe,
                                   scratch);
        break;
    default:
        ispc::RefineBlocksBC6H_ispc(&s, blocks, flags, p, value_src, tones, qmask, mip_peak, items, fp_barrier, probe,
                                    scratch);
        break;
    }
}

}  // extern "C"
