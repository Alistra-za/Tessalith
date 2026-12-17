///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Copyright (c) 2016, Intel Corporation
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated 
// documentation files (the "Software"), to deal in the Software without restriction, including without limitation 
// the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in all copies or substantial portions of 
// the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE 
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, 
// TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE 
// SOFTWARE.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified by Tessalith since 2026-10-09.
// Copyright (C) 2026 Tessalith contributors
// SPDX-License-Identifier: GPL-3.0-or-later
// Upstream MIT licence: LICENSES/ISPCTextureCompressor-license.txt.
// Patches 0001 and 0003 and their original header notes: ../README-VENDOR.md (BC6H patch history).
//
//
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0004, 2026-11-22, ../README-VENDOR.md (BC6H patch history)): BC6H kernel fixes found by
// an audit. Changes are marked "sdc patch 0004". #5, #1, #3 and #2 change BC6H bytes; #6 and #7 do not.
// #6 bc6h_bounds' rgb_span holds three floats.
// #7 bc6h_enc_2p clamps the partition count to the 32 entries of part_list.
// #5 get_span returns the float span (it truncated through an int).
// #1 block_quant keeps each texel's error as a float (an int overflowed on high-contrast blocks).
// #3 bc6h_enc_1p submits the best of its first quantisation and refinements (it submitted the last).
// #2 ep_quant_bc6h takes the endpoint code the decoder rebuilds nearest (its rounding missed it near both ends).
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0006, 2026-11-24, ../README-VENDOR.md (BC6H patch history)): byte-neutral BC6H work from a
// second audit. Changes are marked "sdc patch 0006". BC6H bytes do not change.
// R2 the endpoint quantiser and dequantiser, block_pca_axis and get_pca_bound no longer read or write unused slots.
// zero-div block_quant never divides by a zero endpoint distance.
// Q6 skip-retry bc6h_peak_retry runs no second search for a block the lift left unchanged.
// S1 rank-once bc6h_block_cache ranks the two-region partitions once per block (and once after a lift), not per mode.
// S2 pca-once bc6h_block_cache computes the PCA endpoints once per block (and once after a lift), not once per mode.
// 7a qbounds-once bc6h_build_qbounds builds the endpoint bounds once per encode, not once per admitted selector.
// S4 prune the slow levels skip a mode whose endpoint window cannot beat the best error so far.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0007, 2026-11-25, ../README-VENDOR.md (BC6H patch history)): BC6H quality fixes from a
// second audit. Changes are marked "sdc patch 0007". They change BC6H bytes; the S4 guard does not.
// PCA re-seed compute_axis restarts the power iteration at the largest-variance coordinate when the norm is zero.
// Q5 centre   bc6h_setup aims each channel at the centre of its half code's decode range, not at the bottom edge.
// astra #4    bc6h_enc_1p and bc6h_refine_2p refit endpoints at the decoder's table[q] / 64, not q / (levels - 1).
// Q2 pair     bc6h_enc_1p and bc6h_refine_2p try a bracketing pair for a region the first quantisation collapsed.
// Q1 refine   bc6h_refine_2p refits each pass from the previous pass's indices, as bc6h_enc_1p does.
// Q4 gate     bc6h_test_mode admits mode 2 or 6 when the widest channel fits twice the window and the next fits one.
// Q6 floor    bc6h_setup floors a texel's luminance at 2^-12 of the peak (and 1e-6) in the peak gate's geometric mean.
// astra #6    slow levels: bc6h_test_mode runs the widest variant and also the lowest-bound widened one, if lower.
// astra #5    bc6h_peak_retry lifts a texel below half 0.25 to 2^-12 of its largest channel as a subnormal half code.
// Q3 top-N    at the slow levels bc6h_enc_2p_list refines the Q3_N lowest-error partitions, not only the lowest.
// S4 guard    best_err and block_segment_core's extents start at the finite 1e30f, not 1e99, and bc6h_mode_cannot_win prunes only once it is below it.
// S3 quant    bc6h_block_quant loads each region's endpoints and reciprocal distance once per call, not per texel.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0008, 2026-11-30, ../README-VENDOR.md (BC6H patch history)): a value-domain error
// metric for BC6H, on when bc6h_enc_settings.fastSkipTreshold has bit 16 (v1) or bit 17 (v2) set; no upstream
// profile sets either, and bc6h_enc_copy_settings masks both off. Changes are marked "sdc patch 0008". BC6H bytes
// of every other profile do not change. The shim's veryslow_value profile sets bit 17.
// v1 weights bc6h_setup weights each texel channel by 2^(2(e - emax)) from its source half's exponent, so squared
//            error in half bit patterns becomes squared error in the stored value; every candidate-scoring site
//            (bc6h_quant) and the S4 prune bound (bc6h_window_bound) rank by that weighted error.
// v2 refit   bit 17 also weights the projection that seeds the two index candidates (bc6h_block_quant_w) and
//            refits endpoints by per-channel weighted least squares (bc6h_opt_endpoints_w, via bc6h_refit).
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (sdc patch 0009, ../README-VENDOR.md (BC6H patch history)): L7 NEIGH runs on the value metric
// when fastSkipTreshold bit 23 is set. After the final pick, bc6h_neigh steps each quantised endpoint channel
// by -1, +1, -2 and +2, keeping a representable step on a strict value-error drop.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// Modified for Tessalith (refine, Note NN, ../README-VENDOR.md (BC6H patch history)): the BC6H Max refine, one
// section after CompressBlocksBC6H_ispc whose names start with bc6r_; no existing function changes.
///////////////////////////////////////////////////////////////////////////////////////////////////////////////////////

#ifndef ISPC_UINT_IS_DEFINED
//these are defined in ISPC version 1.13.0 and later
typedef unsigned int8 uint8;
typedef unsigned int32 uint32;
typedef unsigned int64 uint64;
#endif

///////////////////////////
//   generic helpers


inline float RSQRT(float x)
{
    return 1.0f/sqrt(x); // uses rsqrt when compiled with --opt=fast-math
    //return rsqrt(x);
    //return rsqrt_fast(x);
}    

inline void swap_ints(int u[], int v[], uniform int n)
{
    for (uniform int i=0; i<n; i++)
	{
		int t = u[i];
		u[i] = v[i];
		v[i] = t;
	}
}


inline float sq(float v)
{
	return v*v;
}

inline int pow2(int x) 
{
	return 1<<x; 
}

inline float clamp(float v, int a, int b)
{
    return clamp(v, (float)a, (float)b);
}

// the following helpers isolate performance warnings

inline unsigned int32 gather_uint(const uniform unsigned int32* const uniform ptr, int idx)
{
	return ptr[idx]; // (perf warning expected)
}

inline unsigned int32 gather_uint(const varying unsigned int32* const uniform ptr, int idx)
{
	return ptr[idx]; // (perf warning expected)
}

inline int32 gather_int(const uniform int32* const uniform ptr, int idx)
{
	return ptr[idx]; // (perf warning expected)
}

inline float gather_float(varying float* uniform ptr, int idx)
{
	return ptr[idx]; // (perf warning expected)
}

inline void scatter_uint(uniform unsigned int32* ptr, int idx, uint32 value)
{
	ptr[idx] = value; // (perf warning expected)
}

inline void scatter_int(varying int32* uniform ptr, int idx, uint32 value)
{
	ptr[idx] = value; // (perf warning expected)
}

inline uint32 shift_right(uint32 v, const uniform int bits)
{
	return v>>bits; // (perf warning expected)
}

///////////////////////////////////////////////////////////
//				    BC1/BC7 shared

struct rgba_surface
{
	uint8* ptr;
	int width, height, stride;
};


inline void load_block_interleaved_16bit(float block[48], uniform rgba_surface* uniform src, int xx, uniform int yy)
{
    for (uniform int y = 0; y<4; y++)
    for (uniform int x = 0; x<4; x++)
    {
        uniform unsigned int32* uniform src_ptr_r = (unsigned int32*)&src->ptr[(yy * 4 + y)*src->stride + 0];
        uniform unsigned int32* uniform src_ptr_g = (unsigned int32*)&src->ptr[(yy * 4 + y)*src->stride + 2];
        uniform unsigned int32* uniform src_ptr_b = (unsigned int32*)&src->ptr[(yy * 4 + y)*src->stride + 4];
        unsigned int32 xr = gather_uint(src_ptr_r, (xx * 4 + x) * 2);
        unsigned int32 xg = gather_uint(src_ptr_g, (xx * 4 + x) * 2);
        unsigned int32 xb = gather_uint(src_ptr_b, (xx * 4 + x) * 2);

        block[16 * 0 + y * 4 + x] = (int)(xr & 0xFFFF);
        block[16 * 1 + y * 4 + x] = (int)(xg & 0xFFFF);
        block[16 * 2 + y * 4 + x] = (int)(xb & 0xFFFF);
        block[16 * 3 + y * 4 + x] = 0;
    }
}


inline void store_data(uniform uint8 dst[], int width, int xx, uniform int yy, uint32 data[], int data_size)
{
	for (uniform int k=0; k<data_size; k++)
	{
		uniform uint32* dst_ptr = (uint32*)&dst[(yy)*width*data_size];
		scatter_uint(dst_ptr, xx*data_size+k, data[k]);
	}
}


inline void ssymv3(float a[4], float covar[10], float b[4])
{
	a[0] = covar[0]*b[0]+covar[1]*b[1]+covar[2]*b[2];
	a[1] = covar[1]*b[0]+covar[4]*b[1]+covar[5]*b[2];
	a[2] = covar[2]*b[0]+covar[5]*b[1]+covar[7]*b[2];
}

inline void ssymv4(float a[4], float covar[10], float b[4])
{
	a[0] = covar[0]*b[0]+covar[1]*b[1]+covar[2]*b[2]+covar[3]*b[3];
	a[1] = covar[1]*b[0]+covar[4]*b[1]+covar[5]*b[2]+covar[6]*b[3];
	a[2] = covar[2]*b[0]+covar[5]*b[1]+covar[7]*b[2]+covar[8]*b[3];
	a[3] = covar[3]*b[0]+covar[6]*b[1]+covar[8]*b[2]+covar[9]*b[3];
}


inline void compute_axis(float axis[4], float covar[10], uniform const int powerIterations, uniform int channels)
{
	float vec[4] = {1,1,1,1};

    for (uniform int i=0; i<powerIterations; i++)
	{
		if (channels == 3) ssymv3(axis, covar, vec);
        if (channels == 4) ssymv4(axis, covar, vec);
		for (uniform int p=0; p<channels; p++) vec[p] = axis[p];

		if (i%2==1) // renormalize every other iteration
		{
			float norm_sq = 0;
			for (uniform int p=0; p<channels; p++)
				norm_sq += axis[p]*axis[p];

			// sdc patch 0007 (PCA re-seed): an exactly cancelling covariance (rows summing to 0 with eps absorbed)
			// gave a zero vector, and RSQRT(0) * 0 was NaN; restart from the largest-variance coordinate
			// (a not-finite norm is unreachable: covariance entries are at most 2^14 and the vector is
			// renormalised every two iterations)
			if (norm_sq > 0)
			{
				float rnorm = RSQRT(norm_sq);
				for (uniform int p=0; p<channels; p++) vec[p] *= rnorm;
			}
			else
			{
				float best = covar[0];
				vec[0] = 1; vec[1] = 0; vec[2] = 0; vec[3] = 0;
				if (covar[4] > best) { best = covar[4]; vec[0] = 0; vec[1] = 1; vec[2] = 0; vec[3] = 0; }
				if (covar[7] > best) { best = covar[7]; vec[0] = 0; vec[1] = 0; vec[2] = 1; vec[3] = 0; }
				if (channels == 4 && covar[9] > best) { vec[0] = 0; vec[1] = 0; vec[2] = 0; vec[3] = 1; }
			}
		}		
	}

	for (uniform int p=0; p<channels; p++) axis[p] = vec[p];
}

///////////////////////////////////////////////////////////
//					 BC1/BC3 encoding


///////////////////////////
//   BC7 format data

inline uniform const int* uniform get_unquant_table(uniform int bits)
{
    assert(bits>=2 && bits<=4); // invalid bit size

    static uniform const int unquant_table_2bits[] = { 0, 21, 43, 64 };
    static uniform const int unquant_table_3bits[] = { 0, 9, 18, 27, 37, 46, 55, 64 };
    static uniform const int unquant_table_4bits[] = { 0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64 };
    
	uniform const int* uniform unquant_tables[] = {unquant_table_2bits, unquant_table_3bits, unquant_table_4bits};

    return unquant_tables[bits-2];
}

inline uint32 get_pattern(int part_id)
{
	static uniform const uint32 pattern_table[] = {
        0x50505050u, 0x40404040u, 0x54545454u, 0x54505040u, 0x50404000u, 0x55545450u, 0x55545040u, 0x54504000u,
		0x50400000u, 0x55555450u, 0x55544000u, 0x54400000u, 0x55555440u, 0x55550000u, 0x55555500u, 0x55000000u,
		0x55150100u, 0x00004054u, 0x15010000u, 0x00405054u, 0x00004050u, 0x15050100u, 0x05010000u, 0x40505054u,
		0x00404050u, 0x05010100u, 0x14141414u, 0x05141450u, 0x01155440u, 0x00555500u, 0x15014054u, 0x05414150u,
		0x44444444u, 0x55005500u, 0x11441144u, 0x05055050u, 0x05500550u, 0x11114444u, 0x41144114u, 0x44111144u,
		0x15055054u, 0x01055040u, 0x05041050u, 0x05455150u, 0x14414114u, 0x50050550u, 0x41411414u, 0x00141400u,
		0x00041504u, 0x00105410u, 0x10541000u, 0x04150400u, 0x50410514u, 0x41051450u, 0x05415014u, 0x14054150u,
		0x41050514u, 0x41505014u, 0x40011554u, 0x54150140u, 0x50505500u, 0x00555050u, 0x15151010u, 0x54540404u,
		0xAA685050u, 0x6A5A5040u, 0x5A5A4200u, 0x5450A0A8u, 0xA5A50000u, 0xA0A05050u, 0x5555A0A0u, 0x5A5A5050u,
		0xAA550000u, 0xAA555500u, 0xAAAA5500u, 0x90909090u, 0x94949494u, 0xA4A4A4A4u, 0xA9A59450u, 0x2A0A4250u,
		0xA5945040u, 0x0A425054u, 0xA5A5A500u, 0x55A0A0A0u, 0xA8A85454u, 0x6A6A4040u, 0xA4A45000u, 0x1A1A0500u,
		0x0050A4A4u, 0xAAA59090u, 0x14696914u, 0x69691400u, 0xA08585A0u, 0xAA821414u, 0x50A4A450u, 0x6A5A0200u,
		0xA9A58000u, 0x5090A0A8u, 0xA8A09050u, 0x24242424u, 0x00AA5500u, 0x24924924u, 0x24499224u, 0x50A50A50u,
		0x500AA550u, 0xAAAA4444u, 0x66660000u, 0xA5A0A5A0u, 0x50A050A0u, 0x69286928u, 0x44AAAA44u, 0x66666600u,
		0xAA444444u, 0x54A854A8u, 0x95809580u, 0x96969600u, 0xA85454A8u, 0x80959580u, 0xAA141414u, 0x96960000u,
		0xAAAA1414u, 0xA05050A0u, 0xA0A5A5A0u, 0x96000000u, 0x40804080u, 0xA9A8A9A8u, 0xAAAAAA44u, 0x2A4A5254u
	};

	return gather_uint(pattern_table, part_id);
}

inline int get_pattern_mask(int part_id, int j)
{
    static uniform const uint32 pattern_mask_table[] = {
		0xCCCC3333u, 0x88887777u, 0xEEEE1111u, 0xECC81337u, 0xC880377Fu, 0xFEEC0113u, 0xFEC80137u, 0xEC80137Fu,
		0xC80037FFu, 0xFFEC0013u, 0xFE80017Fu, 0xE80017FFu, 0xFFE80017u, 0xFF0000FFu, 0xFFF0000Fu, 0xF0000FFFu,
		0xF71008EFu, 0x008EFF71u, 0x71008EFFu, 0x08CEF731u, 0x008CFF73u, 0x73108CEFu, 0x3100CEFFu, 0x8CCE7331u,
		0x088CF773u, 0x3110CEEFu, 0x66669999u, 0x366CC993u, 0x17E8E817u, 0x0FF0F00Fu, 0x718E8E71u, 0x399CC663u,
		0xAAAA5555u, 0xF0F00F0Fu, 0x5A5AA5A5u, 0x33CCCC33u, 0x3C3CC3C3u, 0x55AAAA55u, 0x96966969u, 0xA55A5AA5u,
		0x73CE8C31u, 0x13C8EC37u, 0x324CCDB3u, 0x3BDCC423u, 0x69969669u, 0xC33C3CC3u, 0x99666699u, 0x0660F99Fu,
		0x0272FD8Du, 0x04E4FB1Bu, 0x4E40B1BFu, 0x2720D8DFu, 0xC93636C9u, 0x936C6C93u, 0x39C6C639u, 0x639C9C63u,
		0x93366CC9u, 0x9CC66339u, 0x817E7E81u, 0xE71818E7u, 0xCCF0330Fu, 0x0FCCF033u, 0x774488BBu, 0xEE2211DDu,
		0x08CC0133u, 0x8CC80037u, 0xCC80006Fu, 0xEC001331u, 0x330000FFu, 0x00CC3333u, 0xFF000033u, 0xCCCC0033u,
		0x0F0000FFu, 0x0FF0000Fu, 0x00F0000Fu, 0x44443333u, 0x66661111u, 0x22221111u, 0x136C0013u, 0x008C8C63u,
		0x36C80137u, 0x08CEC631u, 0x3330000Fu, 0xF0000333u, 0x00EE1111u, 0x88880077u, 0x22C0113Fu, 0x443088CFu,
		0x0C22F311u, 0x03440033u, 0x69969009u, 0x9960009Fu, 0x03303443u, 0x00660699u, 0xC22C3113u, 0x8C0000EFu,
		0x1300007Fu, 0xC4003331u, 0x004C1333u, 0x22229999u, 0x00F0F00Fu, 0x24929249u, 0x29429429u, 0xC30C30C3u,
		0xC03C3C03u, 0x00AA0055u, 0xAA0000FFu, 0x30300303u, 0xC0C03333u, 0x90900909u, 0xA00A5005u, 0xAAA0000Fu,
		0x0AAA0555u, 0xE0E01111u, 0x70700707u, 0x6660000Fu, 0x0EE01111u, 0x07707007u, 0x06660999u, 0x660000FFu,
		0x00660099u, 0x0CC03333u, 0x03303003u, 0x60000FFFu, 0x80807777u, 0x10100101u, 0x000A0005u, 0x08CE8421u
	};

	uint32 mask_packed = gather_uint(pattern_mask_table, part_id);
	int mask0 = mask_packed&0xFFFF;
	int mask1 = mask_packed>>16;

	int mask = (j==2) ? (~mask0)&(~mask1) : ( (j==0) ? mask0 : mask1 );
	return mask;
}

inline void get_skips(int skips[3], int part_id)
{
	static uniform const int skip_table[] = {
        0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 
        0xf0u, 0x20u, 0x80u, 0x20u, 0x20u, 0x80u, 0x80u, 0xf0u, 0x20u, 0x80u, 0x20u, 0x20u, 0x80u, 0x80u, 0x20u, 0x20u,
        0xf0u, 0xf0u, 0x60u, 0x80u, 0x20u, 0x80u, 0xf0u, 0xf0u, 0x20u, 0x80u, 0x20u, 0x20u, 0x20u, 0xf0u, 0xf0u, 0x60u, 
        0x60u, 0x20u, 0x60u, 0x80u, 0xf0u, 0xf0u, 0x20u, 0x20u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0xf0u, 0x20u, 0x20u, 0xf0u,
        0x3fu, 0x38u, 0xf8u, 0xf3u, 0x8fu, 0x3fu, 0xf3u, 0xf8u, 0x8fu, 0x8fu, 0x6fu, 0x6fu, 0x6fu, 0x5fu, 0x3fu, 0x38u, 
        0x3fu, 0x38u, 0x8fu, 0xf3u, 0x3fu, 0x38u, 0x6fu, 0xa8u, 0x53u, 0x8fu, 0x86u, 0x6au, 0x8fu, 0x5fu, 0xfau, 0xf8u,
		0x8fu, 0xf3u, 0x3fu, 0x5au, 0x6au, 0xa8u, 0x89u, 0xfau, 0xf6u, 0x3fu, 0xf8u, 0x5fu, 0xf3u, 0xf6u, 0xf6u, 0xf8u, 
        0x3fu, 0xf3u, 0x5fu, 0x5fu, 0x5fu, 0x8fu, 0x5fu, 0xafu, 0x5fu, 0xafu, 0x8fu, 0xdfu, 0xf3u, 0xcfu, 0x3fu, 0x38u
	};

	int skip_packed = gather_int(skip_table, part_id);
	skips[0] = 0;
	skips[1] = skip_packed>>4;
	skips[2] = skip_packed&15;
}

///////////////////////////
//      PCA helpers

inline void compute_stats_masked(float stats[15], float block[64], int mask, uniform int channels)
{
	for (uniform int i=0; i<15; i++) stats[i] = 0;

	int mask_shifted = mask<<1;
	for (uniform int k=0; k<16; k++)
	{
		mask_shifted >>= 1;
		//if ((mask_shifted&1) == 0) continue;
		int flag = (mask_shifted&1);

		float rgba[4];
		for (uniform int p=0; p<channels; p++) rgba[p] = block[k+p*16];
		
		for (uniform int p=0; p<channels; p++) rgba[p] *= flag;
		stats[14] += flag;

		stats[10] += rgba[0];
		stats[11] += rgba[1];
		stats[12] += rgba[2];

		stats[0] += rgba[0]*rgba[0];
		stats[1] += rgba[0]*rgba[1];
		stats[2] += rgba[0]*rgba[2];

		stats[4] += rgba[1]*rgba[1];
		stats[5] += rgba[1]*rgba[2];

		stats[7] += rgba[2]*rgba[2];

        if (channels==4)
        {
		    stats[13] += rgba[3];

    		stats[3] += rgba[0]*rgba[3];
	    	stats[6] += rgba[1]*rgba[3];
		    stats[8] += rgba[2]*rgba[3];
		    stats[9] += rgba[3]*rgba[3];
        }
	}
}

inline void covar_from_stats(float covar[10], float stats[15], uniform int channels)
{
	covar[0] = stats[0] - stats[10+0]*stats[10+0]/stats[14];
	covar[1] = stats[1] - stats[10+0]*stats[10+1]/stats[14];
	covar[2] = stats[2] - stats[10+0]*stats[10+2]/stats[14];

	covar[4] = stats[4] - stats[10+1]*stats[10+1]/stats[14];
	covar[5] = stats[5] - stats[10+1]*stats[10+2]/stats[14];

	covar[7] = stats[7] - stats[10+2]*stats[10+2]/stats[14];

    if (channels == 4)
    {
        covar[3] = stats[3] - stats[10+0]*stats[10+3]/stats[14];
	    covar[6] = stats[6] - stats[10+1]*stats[10+3]/stats[14];
	    covar[8] = stats[8] - stats[10+2]*stats[10+3]/stats[14];
	    covar[9] = stats[9] - stats[10+3]*stats[10+3]/stats[14];
    }
}

inline void compute_covar_dc_masked(float covar[6], float dc[3], float block[64], int mask, uniform int channels)
{
	float stats[15];
	compute_stats_masked(stats, block, mask, channels);

	covar_from_stats(covar, stats, channels);
	for (uniform int p=0; p<channels; p++) dc[p] = stats[10+p]/stats[14];
}

void block_pca_axis(float axis[4], float dc[4], float block[64], int mask, uniform int channels)
{
	uniform const int powerIterations = 8; // 4 not enough for HQ

    float covar[10];
	compute_covar_dc_masked(covar, dc, block, mask, channels);

    //float var = covar[0] + covar[4] + covar[7] + covar[9] + 256;
    float inv_var = 1.0 / (256 * 256);
    // sdc patch 0006 (R2): covar[3], [6], [8] and [9] were read uninitialised when channels == 3
    for (uniform int k = 0; k < 10; k++)
    {
        if (channels == 4 || (k != 3 && k != 6 && k != 8 && k != 9)) covar[k] *= inv_var;
    }

    float eps = sq(0.001);
    covar[0] += eps;
	covar[4] += eps;
	covar[7] += eps;
	if (channels == 4) covar[9] += eps; // sdc patch 0006 (R2): covar[9] was read uninitialised when channels == 3

	compute_axis(axis, covar, powerIterations, channels);
}

void block_segment_core(float ep[], float block[64], int mask, uniform int channels)
{
	float axis[4];
	float dc[4];
	block_pca_axis(axis, dc, block, mask, channels);
	
	float ext[2];
	// sdc patch 0007 (S4 guard): finite, see :54
	ext[0] = +1e30f;
	ext[1] = -1e30f;

	// find min/max
	int mask_shifted = mask<<1;
	for (uniform int k=0; k<16; k++)
	{
		mask_shifted >>= 1;
		if ((mask_shifted&1) == 0) continue;

		float dot = 0;
		for (uniform int p=0; p<channels; p++)
			dot += axis[p]*(block[16*p+k]-dc[p]);

		ext[0] = min(ext[0], dot);
        ext[1] = max(ext[1], dot);
	}

	// create some distance if the endpoints collapse
	if (ext[1]-ext[0] < 1f)
	{
		ext[0] -= 0.5f;
		ext[1] += 0.5f;
	}

    for (uniform int i=0; i<2; i++)
	for (uniform int p=0; p<channels; p++)
	{
        ep[4*i+p] = ext[i]*axis[p]+dc[p];
    }
}


float get_pca_bound(float covar[10], uniform int channels)
{
    uniform const int powerIterations = 4; // quite approximative, but enough for bounding

    float inv_var = 1.0 / (256 * 256);
    // sdc patch 0006 (R2): covar[3], [6], [8] and [9] were read uninitialised when channels == 3
    for (uniform int k = 0; k < 10; k++)
    {
        if (channels == 4 || (k != 3 && k != 6 && k != 8 && k != 9)) covar[k] *= inv_var;
    }

	float eps = sq(0.001);
	covar[0] += eps;
	covar[4] += eps;
	covar[7] += eps;

	float axis[4];
	compute_axis(axis, covar, powerIterations, channels);

	float vec[4];
    if (channels == 3) ssymv3(vec, covar, axis);
    if (channels == 4) ssymv4(vec, covar, axis);

	float sq_sum = 0f;
	for (uniform int p=0; p<channels; p++) sq_sum += sq(vec[p]);
	float lambda = sqrt(sq_sum);

	float bound = covar[0]+covar[4]+covar[7];
    if (channels == 4) bound += covar[9];
	bound -= lambda;
	bound = max(bound, 0.0);

	return bound;
}


float block_pca_bound_split(float block[64], int mask, float full_stats[15], uniform int channels)
{
    float stats[15];
	compute_stats_masked(stats, block, mask, channels);
    
	float covar1[10];
	covar_from_stats(covar1, stats, channels);
	
	for (uniform int i=0; i<15; i++)
		stats[i] = full_stats[i] - stats[i];

	float covar2[10];
	covar_from_stats(covar2, stats, channels);

	float bound = 0f;
	bound += get_pca_bound(covar1, channels);
	bound += get_pca_bound(covar2, channels);

	return sqrt(bound)*256;
}

///////////////////////////
// endpoint quantization


///////////////////////////
//   pixel quantization

// sdc patch 0007 (S3): BC6H calls the fork bc6h_block_quant below, not this; a fix to either copy belongs in both.
float block_quant(uint32 qblock[2], float block[64], uniform int bits, float ep[], uint32 pattern, uniform int channels)
{
	float total_err = 0;
	uniform const int* uniform unquant_table = get_unquant_table(bits);
    int levels = 1 << bits;

	// 64-bit qblock: 5% overhead in this function
	for (uniform int k=0; k<2; k++) qblock[k] = 0;

	int pattern_shifted = pattern;
	for (uniform int k=0; k<16; k++)
	{
		int j = pattern_shifted&3;
		pattern_shifted >>= 2;

		float proj = 0;
		float div = 0;
		for (uniform int p=0; p<channels; p++)
        {
			float ep_a = gather_float(ep, 8*j+0+p);
			float ep_b = gather_float(ep, 8*j+4+p);
            proj += (block[k+p*16]-ep_a)*(ep_b-ep_a);
            div += sq(ep_b-ep_a);
        }
        
        // sdc patch 0006 (zero-div): BC6H endpoints are integer UF16 values, so div is 0 only for a region whose
        // endpoints are equal in every channel; there 0/0 gave NaN, which (int) turned into INT_MIN and the clamp
        // into index 1. With div >= 1 the numerator is still exactly 0: proj = 0, q1 = clamp(0, 1, levels-1) = 1,
        // and err0 == err1 keeps 1, the same index without the NaN.
        div = max(div, 1.0f);
        proj /= div;
        		
		int q1 = (int)(proj*levels+0.5);
		q1 = clamp(q1, 1, levels-1);
		
		float err0 = 0;
		float err1 = 0;
		int w0 = gather_int(unquant_table, q1-1);
		int w1 = gather_int(unquant_table, q1);

		for (uniform int p=0; p<channels; p++)
		{
			float ep_a = gather_float(ep, 8*j+0+p);
			float ep_b = gather_float(ep, 8*j+4+p);
			float dec_v0 = (int)(((64-w0)*ep_a + w0*ep_b + 32)/64);
			float dec_v1 = (int)(((64-w1)*ep_a + w1*ep_b + 32)/64);
			err0 += sq(dec_v0 - block[k+p*16]);
			err1 += sq(dec_v1 - block[k+p*16]);
		}
		
		float best_err = err1; // sdc patch 0004: was int; a UF16 texel error can exceed 2^31
		int best_q = q1;
		if (err0<err1)
		{
			best_err = err0;
			best_q = q1-1;
		}

		assert(best_q>=0 && best_q<=levels-1);

		qblock[k/8] += ((uint32)best_q) << 4*(k%8);
		total_err += best_err;
    }

	return total_err;
}

// sdc patch 0007 (S3): a fork of block_quant above for BC6H (three channels, one or two regions); a fix to either copy
// belongs in both (the BC7 kernels keep block_quant, so their bytes do not move). It loads each region's endpoints once
// and forms each region's reciprocal distance once, after the zero-div guard, where block_quant gathers 12 endpoint
// values and divides once per texel; the projection multiplies by the reciprocal, which moves the last bit of some
// projections and so some indices (BC6H bytes change). The rest is block_quant's: the rounding and clamp of q1, the two
// candidates with the strict err0 < err1 tie rule, the per-texel error sum and the packing. pairs is the uniform region
// count; with 1, region 1 is never read (bc6h_enc_1p passes an 8-float ep). bc6h_peak_guard keeps its own loop.
float bc6h_block_quant(uint32 qblock[2], float block[64], uniform int bits, float ep[], uint32 pattern, uniform int pairs)
{
    float total_err = 0;
    uniform const int* uniform unquant_table = get_unquant_table(bits);
    int levels = 1 << bits;

    for (uniform int k = 0; k < 2; k++) qblock[k] = 0;

    float a0[3], b0[3], a1[3], b1[3];
    float div0 = 0;
    for (uniform int p = 0; p < 3; p++)
    {
        a0[p] = ep[p];
        b0[p] = ep[4 + p];
        div0 += sq(b0[p] - a0[p]);
    }
    // as block_quant's zero-div guard: a zero-length segment gives proj = 0 and index 1
    float rdiv0 = 1.0f / max(div0, 1.0f);
    float rdiv1 = 0; // formed only for two regions; the one-region path never reads it
    if (pairs == 2)
    {
        float div1 = 0;
        for (uniform int p = 0; p < 3; p++)
        {
            a1[p] = ep[8 + p];
            b1[p] = ep[12 + p];
            div1 += sq(b1[p] - a1[p]);
        }
        rdiv1 = 1.0f / max(div1, 1.0f);
    }

    int pattern_shifted = pattern;
    for (uniform int k = 0; k < 16; k++)
    {
        int j = pattern_shifted & 3;
        pattern_shifted >>= 2;

        float ea[3], eb[3];
        float rdiv = rdiv0;
        if (pairs == 2)
        {
            rdiv = (j == 0) ? rdiv0 : rdiv1;
            for (uniform int p = 0; p < 3; p++)
            {
                ea[p] = (j == 0) ? a0[p] : a1[p];
                eb[p] = (j == 0) ? b0[p] : b1[p];
            }
        }
        else
        {
            for (uniform int p = 0; p < 3; p++)
            {
                ea[p] = a0[p];
                eb[p] = b0[p];
            }
        }

        float proj = 0;
        for (uniform int p = 0; p < 3; p++)
            proj += (block[k + p * 16] - ea[p]) * (eb[p] - ea[p]);
        proj *= rdiv;

        int q1 = (int)(proj * levels + 0.5);
        q1 = clamp(q1, 1, levels - 1);

        float err0 = 0;
        float err1 = 0;
        int w0 = gather_int(unquant_table, q1 - 1);
        int w1 = gather_int(unquant_table, q1);

        for (uniform int p = 0; p < 3; p++)
        {
            float dec_v0 = (int)(((64 - w0) * ea[p] + w0 * eb[p] + 32) / 64);
            float dec_v1 = (int)(((64 - w1) * ea[p] + w1 * eb[p] + 32) / 64);
            err0 += sq(dec_v0 - block[k + p * 16]);
            err1 += sq(dec_v1 - block[k + p * 16]);
        }

        float best_err = err1;
        int best_q = q1;
        if (err0 < err1)
        {
            best_err = err0;
            best_q = q1 - 1;
        }

        assert(best_q >= 0 && best_q <= levels - 1);

        qblock[k / 8] += ((uint32)best_q) << 4 * (k % 8);
        total_err += best_err;
    }

    return total_err;
}

///////////////////////////
// LS endpoint refinement

void opt_endpoints(float ep[], float block[64], uniform int bits, uint32 qblock[2], int mask, uniform int channels)
{
	uniform int levels = 1 << bits;
    
	float Atb1[4] = {0,0,0,0};
	float sum_q = 0;
	float sum_qq = 0;
	float sum[5] = {0,0,0,0,0};
                
	int mask_shifted = mask<<1;
	for (uniform int k1=0; k1<2; k1++)
	{
		uint32 qbits_shifted = qblock[k1];
		for (uniform int k2=0; k2<8; k2++)
		{
			uniform int k = k1*8+k2;
			float q = (int)(qbits_shifted&15);
			qbits_shifted >>= 4;

			mask_shifted >>= 1;
			if ((mask_shifted&1) == 0) continue;
		
			int x = (levels-1)-q;
			int y = q;
            
			sum_q += q;
			sum_qq += q*q;

			sum[4] += 1;
			for (uniform int p=0; p<channels; p++) sum[p] += block[k+p*16];
			for (uniform int p=0; p<channels; p++) Atb1[p] += x*block[k+p*16];
		}
	}
        
	float Atb2[4];
	for (uniform int p=0; p<channels; p++) 
	{
		//sum[p] = dc[p]*16;
		Atb2[p] = (levels-1)*sum[p]-Atb1[p];
	}
        
	float Cxx = sum[4]*sq(levels-1)-2*(levels-1)*sum_q+sum_qq;
	float Cyy = sum_qq;
	float Cxy = (levels-1)*sum_q-sum_qq;
	float scale = (levels-1) / (Cxx*Cyy - Cxy*Cxy);

    for (uniform int p=0; p<channels; p++)
    {
        ep[0+p] = (Atb1[p]*Cyy - Atb2[p]*Cxy)*scale;
        ep[4+p] = (Atb2[p]*Cxx - Atb1[p]*Cxy)*scale;
			
		//ep[0+p] = clamp(ep[0+p], 0, 255);
		//ep[4+p] = clamp(ep[4+p], 0, 255);
    }

	if (abs(Cxx*Cyy - Cxy*Cxy) < 0.001)
	{
		// flatten
		for (uniform int p=0; p<channels; p++)
		{
			ep[0+p] = sum[p]/sum[4];
			ep[4+p] = ep[0+p];
		}
	}
}

// sdc patch 0007 (astra #4): BC6H's least-squares refit with the decoder's weights. opt_endpoints fits index q at
// q / (levels - 1), but the decoder interpolates at table[q] / 64 (get_unquant_table), up to 0.53/64 of the segment
// apart. This fork (three channels; opt_endpoints stays for BC7) fits w = table[q], x = 64 - w, and takes the
// determinant from the exact integer form n * Sww - Sw * Sw (Cxx * Cyy - Cxy * Cxy is 64 * 64 times it).
void bc6h_opt_endpoints(float ep[], float block[64], uniform int bits, uint32 qblock[2], int mask)
{
    uniform const int* uniform unquant_table = get_unquant_table(bits);

    float Atb1[3] = {0, 0, 0};
    float sum[3] = {0, 0, 0};
    int n = 0;
    int sum_w = 0;
    int sum_ww = 0; // at most 16 * 64 * 64

    int mask_shifted = mask << 1;
    for (uniform int k1 = 0; k1 < 2; k1++)
    {
        uint32 qbits_shifted = qblock[k1];
        for (uniform int k2 = 0; k2 < 8; k2++)
        {
            uniform int k = k1 * 8 + k2;
            int q = qbits_shifted & 15;
            qbits_shifted >>= 4;

            mask_shifted >>= 1;
            if ((mask_shifted & 1) == 0) continue;

            int w = gather_int(unquant_table, q);
            int x = 64 - w;

            n += 1;
            sum_w += w;
            sum_ww += w * w;
            for (uniform int p = 0; p < 3; p++) sum[p] += block[k + p * 16];
            for (uniform int p = 0; p < 3; p++) Atb1[p] += x * block[k + p * 16];
        }
    }

    int det_s = n * sum_ww - sum_w * sum_w; // 0 exactly when every included texel has one weight
    float Cxx = 64 * 64 * n - 2 * 64 * sum_w + sum_ww;
    float Cyy = sum_ww;
    float Cxy = 64 * sum_w - sum_ww;
    float scale = 1.0f / (64 * (det_s > 0 ? det_s : 1)); // the select keeps every lane's divisor non-zero

    for (uniform int p = 0; p < 3; p++)
    {
        float Atb2 = 64 * sum[p] - Atb1[p]; // the sum of w * v
        ep[0 + p] = (Atb1[p] * Cyy - Atb2 * Cxy) * scale;
        ep[4 + p] = (Atb2 * Cxx - Atb1[p] * Cxy) * scale;
    }

    if (det_s == 0)
    {
        // flatten to the mean, as opt_endpoints does
        for (uniform int p = 0; p < 3; p++)
        {
            ep[0 + p] = sum[p] / n;
            ep[4 + p] = ep[0 + p];
        }
    }
}

//////////////////////////
// parameter estimation


void partial_sort_list(int list[], uniform int length, uniform int partial_count)
{
	for (uniform int k=0; k<partial_count; k++)
	{
		int best_idx = k;
		int best_value = list[k];
		for (uniform int i=k+1; i<length; i++)
		{
			if (best_value > list[i])
			{
				best_value = list[i];
				best_idx = i;
			}
		}

		// swap
		scatter_int(list, best_idx, list[k]);
		list[k] = best_value;
	}
}


//////////////////////////
// BC7 bitstream coding

void bc7_code_apply_swap_mode456(int qep[], uniform int channels, uint32 qblock[2], uniform int bits)
{
	uniform int levels = 1 << bits;
	if ((qblock[0]&15)>=levels/2)
    {
		swap_ints(&qep[0], &qep[channels], channels);
            
		for (uniform int k=0; k<2; k++)
			qblock[k] = (uint32)(0x11111111*(levels-1)) - qblock[k];
    }

	assert((qblock[0]&15) < levels/2);
}

int bc7_code_apply_swap_mode01237(int qep[], uint32 qblock[2], uniform int mode, int part_id)
{
	uniform int bits = 2;  if (mode == 0 || mode == 1) bits = 3;
    uniform int pairs = 2; if (mode == 0 || mode == 2) pairs = 3;

	int flips = 0;
	uniform int levels = 1 << bits;
	int skips[3];
	get_skips(skips, part_id);

	for (uniform int j=0; j<pairs; j++)
	{
		int k0 = skips[j];
		//int q = (qblock[k0/8]>>((k0%8)*4))&15;
		int q = ((gather_uint(qblock, k0>>3)<<(28-(k0&7)*4))>>28);
		
		if (q>=levels/2)
		{
			swap_ints(&qep[8*j], &qep[8*j+4], 4);
			uint32 pmask = get_pattern_mask(part_id, j);
			flips |= pmask;
		}
    }

	return flips;
}

void put_bits(uint32 data[5], uniform int* uniform pos, uniform int bits, int v)
{
	assert(v<pow2(bits));
	data[*pos/32] |= ((uint32)v) << (*pos%32);
	if (*pos%32+bits>32)
	{
		data[*pos/32+1] |= shift_right(v, 32-*pos%32);
	}
	*pos += bits;
}

inline void data_shl_1bit_from(uint32 data[5], int from)
{
	if (from < 96)
	{
		assert(from > 64+10);

		uint32 shifted = (data[2]>>1) | (data[3]<<31); 
		uint32 mask = (pow2(from-64)-1)>>1;
		data[2] = (mask&data[2]) | (~mask&shifted);
		data[3] = (data[3]>>1) | (data[4]<<31);
		data[4] = data[4]>>1;
	}
	else if (from < 128)
	{
		uint32 shifted = (data[3]>>1) | (data[4]<<31); 
		uint32 mask = (pow2(from-96)-1)>>1;
		data[3] = (mask&data[3]) | (~mask&shifted);
		data[4] = data[4]>>1;
	}
}

void bc7_code_qblock(uint32 data[5], uniform int* uniform pPos, uint32 qblock[2], uniform int bits, int flips)
{
	uniform int levels = 1 << bits;
	int flips_shifted = flips;
	for (uniform int k1=0; k1<2; k1++)
	{
		uint32 qbits_shifted = qblock[k1];
		for (uniform int k2=0; k2<8; k2++)
		{
			int q = qbits_shifted&15;
			if ((flips_shifted&1)>0) q = (levels-1)-q;

			if (k1==0 && k2==0)	put_bits(data, pPos, bits-1, q);
			else				put_bits(data, pPos, bits  , q);
			qbits_shifted >>= 4;
			flips_shifted >>= 1;
		}
	}
}

void bc7_code_adjust_skip_mode01237(uint32 data[5], uniform int mode, int part_id)
{
	uniform int bits = 2;  if (mode == 0 || mode == 1) bits = 3;
    uniform int pairs = 2; if (mode == 0 || mode == 2) pairs = 3;
		
	int skips[3];
	get_skips(skips, part_id);

	if (pairs>2 && skips[1] < skips[2])
	{
		int t = skips[1]; skips[1] = skips[2]; skips[2] = t;
	}

	for (uniform int j=1; j<pairs; j++)
	{
		int k = skips[j];
		data_shl_1bit_from(data, 128+(pairs-1)-(15-k)*bits);
	}
}


///////////////////////////////////////////////////////////
//					 BC6H encoding

struct bc6h_enc_settings
{
    bool slow_mode;
    bool fast_mode;
    int refineIterations_1p;
    int refineIterations_2p;
    int fastSkipTreshold;
};

struct bc6h_enc_state
{
    float block[64];

    float best_err;
    uint32 best_data[5];	// 4, +1 margin for skips

    float rgb_bounds[6];
    float max_span;
    int max_span_idx;

    int mode;
    int epb;
    int qbounds[8];

    // settings
    uniform bool slow_mode;
    uniform bool fast_mode;
    uniform int refineIterations_1p;
    uniform int refineIterations_2p;
    uniform int fastSkipTreshold;

    // sdc patch 0001: peak-preserving mode (slow_mode and fast_mode both set, a combination no upstream profile uses)
    uniform bool peak_mode;
    int peak_k;         // texel with the largest source luminance, -1 when the block is not guarded
    float peak_lum;     // its source luminance
    float orig[48];     // the UF16 block before bc6h_peak_retry lifts it

    // sdc patch 0008: fastSkipTreshold bit 16 (masked off in bc6h_enc_copy_settings), a value no upstream
    // profile uses. Candidates are ranked by squared error weighted per texel and channel by the square of the
    // source half's value step (2^(e-25), constant within an octave), so ranking follows squared error in the stored
    // value, not in the half bit pattern. Weights are normalised to the block's largest (exact powers of two).
    uniform bool value_mode;
    uniform bool value_refit; // sdc patch 0008 (v2): fastSkipTreshold bit 17 (implies value_mode): weighted projection and refit
    float wgt[48];

    // sdc patch 0009: fastSkipTreshold bit 23 enables NEIGH on the value profile.
    uniform bool max_neigh;

    // sdc patch 0009 (NEIGH): the winner behind best_data, written beside it (bc6h_keep_winner): its mode, partition
    // (-1 for one region), endpoint bits, quantised endpoints and indices
    int w_mode;
    int w_part;
    int w_epb;
    int w_qep[16];
    uint32 w_qblock[2];

    // sdc patch 0006 (7a): the span and widened channel of the last admitted selector; bounds are built once,
    // before the encode
    float q_span;
    // sdc patch 0006 (7a)
    int q_wide;

    int part_list[32];  // sdc patch 0006 (S1): partitions ranked once per block and retry pass (bc6h_block_cache)
    // sdc patch 0006 (S2): the one-region PCA endpoints, once per block and retry pass (bc6h_block_cache); read-only
    // for users
    float pca_ep_1p[8];
    // sdc patch 0006 (S2): rank k's two regions at [k * 16 .. k * 16 + 15], laid out as ep[16] in
    // bc6h_enc_2p_part_fast
    float pca_ep_2p[32 * 16];
};

void bc6h_code_2p(uint32 data[5], int pqep[], uint32 qblock[2], int part_id, int mode);
void bc6h_code_1p(uint32 data[5], int qep[8], uint32 qblock[2], int mode);

///////////////////////////
//   BC6H format data

inline uniform int get_mode_prefix(uniform int mode)
{
    static uniform const int mode_prefix_table[] =
    {
        0, 1, 2, 6, 10, 14, 18, 22, 26, 30, 3, 7, 11, 15
    };

    return mode_prefix_table[mode];
}

inline uniform float get_span(uniform int mode)
{
    static uniform const float span_table[] =
    {
        0.9 * 0xFFFF /  64, //  (0) 4 / 10
        0.9 * 0xFFFF /   4, //  (1) 5 / 7
        0.8 * 0xFFFF / 256, //  (2) 3 / 11
        -1, -1,
        0.9 * 0xFFFF /  32, //  (5) 4 / 9
        0.9 * 0xFFFF /  16, //  (6) 4 / 8
        -1, -1,
        0xFFFF,             //  (9) absolute
        0xFFFF,             // (10) absolute
        0.95 * 0xFFFF / 8,  // (11) 8 / 11
        0.95 * 0xFFFF / 32, // (12) 7 / 12
        6,                  // (13) 3 / 16
    };

    uniform float span = span_table[mode]; // sdc patch 0004: was int, which truncated 921.6, 204.8, 1843.2, 3686.3, 14745.4, 7782.3 and 1945.6
    assert(span > 0);
    return span;
}

inline uniform int get_mode_bits(uniform int mode)
{
    static uniform const int mode_bits_table[] =
    {
        10,  7, 11, -1, -1,
         9,  8, -1, -1,  6,
        10, 11, 12, 16,
    };

    uniform int mode_bits = mode_bits_table[mode];
    assert(mode_bits > 0);
    return mode_bits;
}

///////////////////////////
// endpoint quantization

inline int unpack_to_uf16(uint32 v, int bits)
{
    if (bits >= 15) return v;
    if (v == 0) return 0;
    if (v == (1<<bits)-1) return 0xFFFF;

    return (v * 2 + 1) << (15-bits);
}

void ep_quant_bc6h(int qep[], float ep[], int bits, uniform int pairs)
{
    int levels = 1 << bits;

    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
    {
        // sdc patch 0006 (R2): slot 3 of each endpoint was read uninitialised; the body indexes i * 4 + p
        // sdc patch 0004: take the code the decoder rebuilds nearest to ep, the lower one on a tie (upstream's
        // round(ep * (levels - 1) / 65535) missed it by up to one code near both ends of the range).
        // With s = 65536 / levels, unpack_to_uf16 rebuilds an interior code q (1..levels-2) at (q + 0.5) * s, so the
        // interior code nearest to e is the q with q * s < e <= (q + 1) * s: ceil(e / s) - 1, clamped to 1..levels-2.
        // At e = (q + 1) * s the codes q and q + 1 tie and ceil keeps the lower. e / s = e * levels / 65536 is exact in
        // float (both are powers of two), so this is one multiply.
        // The end codes are not centred: 0 rebuilds 0 and levels - 1 rebuilds 65535. Code 0 can be nearer than the
        // interior code only when that is 1 (e <= 0.75 * s), and levels - 1 only when it is levels - 2, so one compare
        // there decides, with the same distances and tie rule as a search of every code.
        // Clamping ep first keeps out-of-range endpoints at the end codes and keeps (int) in range.
        // bits >= 15 (mode 13) keeps upstream's rule, which is already nearest there.
        int v;
        if (bits >= 15)
        {
            v = ((int)(ep[i * 4 + p] / (256 * 256f - 1) * (levels - 1) + 0.5));
        }
        else
        {
            float e = clamp(ep[i * 4 + p], 0.0f, 65535.0f);
            v = clamp((int)ceil(e * levels / 65536.0f) - 1, 1, levels - 2);
            if (v == 1)
            {
                if (e <= abs((float)unpack_to_uf16(1, bits) - e)) v = 0; // e is code 0's distance; a tie keeps 0
            }
            else if (v == levels - 2)
            {
                float d_top = abs((float)unpack_to_uf16((uint32)(levels - 1), bits) - e);
                if (d_top < abs((float)unpack_to_uf16((uint32)v, bits) - e)) v = levels - 1; // a tie keeps levels - 2
            }
        }
        qep[i * 4 + p] = clamp(v, 0, levels - 1);
    }
}

void ep_dequant_bc6h(float ep[], int qep[], int bits, uniform int pairs)
{
    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
        ep[i * 4 + p] = unpack_to_uf16(qep[i * 4 + p], bits); // sdc patch 0006 (R2): slot 3 was read uninitialised
}

void ep_quant_dequant_bc6h(bc6h_enc_state state[], int qep[], float ep[], uniform int pairs)
{
    int bits = state->epb;
    ep_quant_bc6h(qep, ep, bits, pairs);

    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
    {
        qep[i * 4 + p] = clamp(qep[i * 4 + p], state->qbounds[p], state->qbounds[4 + p]);
    }

    ep_dequant_bc6h(ep, qep, bits, pairs);

}

// sdc patch 0008: bc6h_block_quant with each texel channel's squared error weighted by wgt, in both the choice
// between the two indices around the projection and the returned sum. The projection, the endpoints and the
// interpolation stay in the UF16 (bit-pattern) domain, where BC6H interpolates.
// sdc patch 0008 (v2, wproj): the projection that seeds the two index candidates is weighted too.
float bc6h_block_quant_w(uint32 qblock[2], float block[64], float wgt[48], uniform int bits, float ep[], uint32 pattern, uniform int pairs, uniform bool wproj)
{
    float total_err = 0;
    uniform const int* uniform unquant_table = get_unquant_table(bits);
    int levels = 1 << bits;

    for (uniform int k = 0; k < 2; k++) qblock[k] = 0;

    float a0[3], b0[3], a1[3], b1[3];
    float div0 = 0;
    for (uniform int p = 0; p < 3; p++)
    {
        a0[p] = ep[p];
        b0[p] = ep[4 + p];
        div0 += sq(b0[p] - a0[p]);
    }
    float rdiv0 = 1.0f / max(div0, 1.0f);
    float rdiv1 = 0;
    if (pairs == 2)
    {
        float div1 = 0;
        for (uniform int p = 0; p < 3; p++)
        {
            a1[p] = ep[8 + p];
            b1[p] = ep[12 + p];
            div1 += sq(b1[p] - a1[p]);
        }
        rdiv1 = 1.0f / max(div1, 1.0f);
    }

    int pattern_shifted = pattern;
    for (uniform int k = 0; k < 16; k++)
    {
        int j = pattern_shifted & 3;
        pattern_shifted >>= 2;

        float ea[3], eb[3];
        float rdiv = rdiv0;
        if (pairs == 2)
        {
            rdiv = (j == 0) ? rdiv0 : rdiv1;
            for (uniform int p = 0; p < 3; p++)
            {
                ea[p] = (j == 0) ? a0[p] : a1[p];
                eb[p] = (j == 0) ? b0[p] : b1[p];
            }
        }
        else
        {
            for (uniform int p = 0; p < 3; p++)
            {
                ea[p] = a0[p];
                eb[p] = b0[p];
            }
        }

        float proj = 0;
        if (wproj)
        {
            float wnum = 0;
            float wdiv = 0;
            for (uniform int p = 0; p < 3; p++)
            {
                float wt = wgt[k + p * 16];
                wnum += wt * (block[k + p * 16] - ea[p]) * (eb[p] - ea[p]);
                wdiv += wt * sq(eb[p] - ea[p]);
            }
            proj = (wdiv > 0) ? wnum / wdiv : 0.0f;
        }
        else
        {
            for (uniform int p = 0; p < 3; p++)
                proj += (block[k + p * 16] - ea[p]) * (eb[p] - ea[p]);
            proj *= rdiv;
        }

        int q1 = (int)(proj * levels + 0.5);
        q1 = clamp(q1, 1, levels - 1);

        float err0 = 0;
        float err1 = 0;
        int w0 = gather_int(unquant_table, q1 - 1);
        int w1 = gather_int(unquant_table, q1);

        for (uniform int p = 0; p < 3; p++)
        {
            float dec_v0 = (int)(((64 - w0) * ea[p] + w0 * eb[p] + 32) / 64);
            float dec_v1 = (int)(((64 - w1) * ea[p] + w1 * eb[p] + 32) / 64);
            float wt = wgt[k + p * 16];
            err0 += wt * sq(dec_v0 - block[k + p * 16]);
            err1 += wt * sq(dec_v1 - block[k + p * 16]);
        }

        float best_err = err1;
        int best_q = q1;
        if (err0 < err1)
        {
            best_err = err0;
            best_q = q1 - 1;
        }

        qblock[k / 8] += ((uint32)best_q) << 4 * (k % 8);
        total_err += best_err;
    }

    return total_err;
}

// sdc patch 0008: every candidate quantisation goes through here; value_mode is uniform, so the plain levels
// take the unchanged bc6h_block_quant.
inline float bc6h_quant(bc6h_enc_state state[], uint32 qblock[2], uniform int bits, float ep[], uint32 pattern, uniform int pairs)
{
    if (state->value_refit) return bc6h_block_quant_w(qblock, state->block, state->wgt, bits, ep, pattern, pairs, true);
    if (state->value_mode) return bc6h_block_quant_w(qblock, state->block, state->wgt, bits, ep, pattern, pairs, false);
    return bc6h_block_quant(qblock, state->block, bits, ep, pattern, pairs);
}

// sdc patch 0008 (v2): bc6h_opt_endpoints with each texel channel weighted by wgt. The weights differ per
// channel, so each channel solves its own 2x2 system in the decoder's weights (x = (64 - w) / 64, y = w / 64). Each
// channel's weights are scaled to its largest in the region first (the solution does not change). A near-singular
// channel (every included texel on one index, or the weight held by one index) takes the weighted mean.
void bc6h_opt_endpoints_w(float ep[], float block[64], float wgt[48], uniform int bits, uint32 qblock[2], int mask)
{
    uniform const int* uniform unquant_table = get_unquant_table(bits);

    float wmax[3] = {0, 0, 0};
    int mask_shifted = mask << 1;
    for (uniform int k = 0; k < 16; k++)
    {
        mask_shifted >>= 1;
        if ((mask_shifted & 1) == 0) continue;
        for (uniform int p = 0; p < 3; p++) wmax[p] = max(wmax[p], wgt[k + p * 16]);
    }
    float rw[3];
    for (uniform int p = 0; p < 3; p++) rw[p] = 1.0f / max(wmax[p], 1e-30f);

    float sxx[3] = {0, 0, 0}, sxy[3] = {0, 0, 0}, syy[3] = {0, 0, 0};
    float sxv[3] = {0, 0, 0}, syv[3] = {0, 0, 0}, sw[3] = {0, 0, 0}, swv[3] = {0, 0, 0};
    mask_shifted = mask << 1;
    for (uniform int k1 = 0; k1 < 2; k1++)
    {
        uint32 qbits_shifted = qblock[k1];
        for (uniform int k2 = 0; k2 < 8; k2++)
        {
            uniform int k = k1 * 8 + k2;
            int q = qbits_shifted & 15;
            qbits_shifted >>= 4;

            mask_shifted >>= 1;
            if ((mask_shifted & 1) == 0) continue;

            float y = gather_int(unquant_table, q) * (1.0f / 64);
            float x = 1.0f - y;
            for (uniform int p = 0; p < 3; p++)
            {
                float wt = wgt[k + p * 16] * rw[p];
                float v = block[k + p * 16];
                sxx[p] += wt * x * x;
                sxy[p] += wt * x * y;
                syy[p] += wt * y * y;
                sxv[p] += wt * x * v;
                syv[p] += wt * y * v;
                sw[p] += wt;
                swv[p] += wt * v;
            }
        }
    }

    for (uniform int p = 0; p < 3; p++)
    {
        float det = sxx[p] * syy[p] - sxy[p] * sxy[p];
        if (det > 1e-6f * sxx[p] * syy[p] && det > 0)
        {
            ep[0 + p] = (sxv[p] * syy[p] - syv[p] * sxy[p]) / det;
            ep[4 + p] = (syv[p] * sxx[p] - sxv[p] * sxy[p]) / det;
        }
        else
        {
            ep[0 + p] = swv[p] / max(sw[p], 1e-30f);
            ep[4 + p] = ep[0 + p];
        }
    }
}

// sdc patch 0008 (v2): every refit goes through here.
inline void bc6h_refit(bc6h_enc_state state[], float ep[], uniform int bits, uint32 qblock[2], int mask)
{
    if (state->value_refit) bc6h_opt_endpoints_w(ep, state->block, state->wgt, bits, qblock, mask);
    else bc6h_opt_endpoints(ep, state->block, bits, qblock, mask);
}

// sdc patch 0001: luminance of a half given as a UF16 code (the decoder's (code * 31) >> 6).
inline float bc6h_uf16_lum(float r, float g, float b)
{
    return 0.2126f * half_to_float((unsigned int16)(((int)r * 31) >> 6))
         + 0.7152f * half_to_float((unsigned int16)(((int)g * 31) >> 6))
         + 0.0722f * half_to_float((unsigned int16)(((int)b * 31) >> 6));
}

// sdc patch 0001: in a guarded block (peak mode, peak_k >= 0) a candidate is ranked by its squared error against the
// unlifted block (state->orig), and one that decodes the brightest texel below 0.9 of its source luminance ranks
// after every candidate that keeps it (the error stays monotonic within each group). Otherwise err is unchanged.
float bc6h_peak_guard(bc6h_enc_state state[], float err, float ep[], uint32 qblock[2], uint32 pattern, uniform int bits)
{
    if (!state->peak_mode) return err;
    if (state->peak_k < 0) return err;
    uniform const int* uniform unquant_table = get_unquant_table(bits);
    float terr = 0;
    float peak_dec[3];
    for (uniform int k = 0; k < 16; k++)
    {
        int j = (pattern >> (2 * k)) & 3;
        int w = gather_int(unquant_table, (qblock[k / 8] >> (4 * (k % 8))) & 15);
        for (uniform int p = 0; p < 3; p++)
        {
            float ep_a = gather_float(ep, 8*j+0+p);
            float ep_b = gather_float(ep, 8*j+4+p);
            float dec = (int)(((64-w)*ep_a + w*ep_b + 32)/64); // as block_quant
            terr += sq(dec - state->orig[p * 16 + k]);
            if (k == state->peak_k) peak_dec[p] = dec;
        }
    }
    if (bc6h_uf16_lum(peak_dec[0], peak_dec[1], peak_dec[2]) >= 0.9f * state->peak_lum) return terr;
    return (terr + 1) * 1e13f;
}

// sdc patch 0007 (Q2): a region whose two endpoints quantise to one code in every channel decodes flat at the cell
// centre, and a refit cannot leave it (every texel takes one index, so the refit flattens to the mean, on the same
// code). For each such region this tries a bracketing pair per channel: the largest code that rebuilds at or below the
// region's minimum and the smallest at or above its maximum, by direct inversion (no scan of codes), oriented by the
// sign of the channel's covariance with the region's widest channel (a componentwise low-to-high pair would force a
// positive correlation), and clamped to qbounds. A channel that is constant in the region keeps its code. The whole
// block is rescored (the peak guard included) and the pair replaces qep, ep and qblock only when its error is lower.
// The callers run it on the first quantisation only (the refine passes then refit from the kept indices); Veryfast's
// one-region candidate is that first quantisation, so a slower level's candidates still include it. Bracketing every
// refine pass too cost about 10 % at Basic for a gain inside the noise. A candidate with no collapsed region costs the
// integer compares only.
float bc6h_bracket_collapsed(bc6h_enc_state state[], int qep[], float ep[], uint32 qblock[2], float err, uint32 pattern, int part_id, uniform int pairs)
{
    uniform int bits = (pairs == 2) ? 3 : 4; // index bits, as bc6h_block_quant and bc6h_peak_guard take them
    bool collapsed[2] = { false, false };
    bool any = false;
    for (uniform int j = 0; j < pairs; j++)
    {
        collapsed[j] = qep[j * 8 + 0] == qep[j * 8 + 4] && qep[j * 8 + 1] == qep[j * 8 + 5] && qep[j * 8 + 2] == qep[j * 8 + 6];
        any = any || collapsed[j];
    }
    if (!any) return err;

    int epb = state->epb;
    int levels = 1 << epb;
    int nqep[16];
    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
        nqep[i * 4 + p] = qep[i * 4 + p];
    bool changed = false;

    for (uniform int j = 0; j < pairs; j++)
    {
        if (collapsed[j])
        {
            int mask = 0xFFFF;
            if (pairs == 2) mask = get_pattern_mask(part_id, j);

            float vmin[3], vmax[3], mean[3];
            float n = 0;
            for (uniform int p = 0; p < 3; p++)
            {
                vmin[p] = 1e30f;
                vmax[p] = -1e30f;
                mean[p] = 0;
            }
            for (uniform int k = 0; k < 16; k++)
            {
                if (((mask >> k) & 1) != 0)
                {
                    n += 1;
                    for (uniform int p = 0; p < 3; p++)
                    {
                        float v = state->block[p * 16 + k];
                        vmin[p] = min(vmin[p], v);
                        vmax[p] = max(vmax[p], v);
                        mean[p] += v;
                    }
                }
            }
            for (uniform int p = 0; p < 3; p++) mean[p] /= n;

            // the widest channel d (the first on a tie), and each channel's covariance with it (d's own is >= 0)
            int d = 0;
            float d_span = vmax[0] - vmin[0];
            if (vmax[1] - vmin[1] > d_span) { d = 1; d_span = vmax[1] - vmin[1]; }
            if (vmax[2] - vmin[2] > d_span) d = 2;
            float cov[3] = { 0, 0, 0 };
            for (uniform int k = 0; k < 16; k++)
            {
                if (((mask >> k) & 1) != 0)
                {
                    float dv = state->block[k] - mean[0];
                    if (d == 1) dv = state->block[16 + k] - mean[1];
                    if (d == 2) dv = state->block[32 + k] - mean[2];
                    for (uniform int p = 0; p < 3; p++) cov[p] += (state->block[p * 16 + k] - mean[p]) * dv;
                }
            }

            for (uniform int p = 0; p < 3; p++)
            {
                if (vmin[p] < vmax[p])
                {
                    int lo, hi;
                    if (epb >= 15)
                    {
                        lo = (int)floor(vmin[p]);
                        hi = (int)ceil(vmax[p]);
                    }
                    else
                    {
                        // interior code q rebuilds at (q + 0.5) * 65536 / levels (ep_quant_bc6h); code 0 at 0,
                        // the top at 65535
                        lo = clamp((int)floor(vmin[p] * levels / 65536.0f - 0.5f), 0, levels - 2);
                        if (unpack_to_uf16(lo + 1, epb) <= vmin[p]) lo += 1; // only the top code can pass
                        hi = clamp((int)ceil(vmax[p] * levels / 65536.0f - 0.5f), 1, levels - 1);
                        // no hi - 1 check: code 0 rebuilds 0, below vmax (> vmin >= 0), and ceil is exact above it
                    }
                    lo = clamp(lo, state->qbounds[p], state->qbounds[4 + p]);
                    hi = clamp(hi, state->qbounds[p], state->qbounds[4 + p]);
                    int a = (cov[p] >= 0) ? lo : hi;
                    int b = (cov[p] >= 0) ? hi : lo;
                    changed = changed || a != nqep[j * 8 + p] || b != nqep[j * 8 + 4 + p];
                    nqep[j * 8 + p] = a;
                    nqep[j * 8 + 4 + p] = b;
                }
            }
        }
    }
    if (!changed) return err; // every collapsed channel is constant, or the clamp kept its code

    float nep[16];
    ep_dequant_bc6h(nep, nqep, epb, pairs);
    uint32 nqblock[2];
    float nerr = bc6h_quant(state, nqblock, bits, nep, pattern, pairs); // sdc patch 0007 (S3)
    nerr = bc6h_peak_guard(state, nerr, nep, nqblock, pattern, bits);
    if (nerr < err)
    {
        for (uniform int i = 0; i < 2 * pairs; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            qep[i * 4 + p] = nqep[i * 4 + p];
            ep[i * 4 + p] = nep[i * 4 + p];
        }
        for (uniform int k = 0; k < 2; k++) qblock[k] = nqblock[k];
        return nerr;
    }
    return err;
}

//////////////////////////
// parameter estimation

// sdc patch 0006 (S2): the number of ranked partitions bc6h_block_cache fills and bc6h_enc_2p searches; one helper so
// writer and reader cannot differ (a mismatch would read unwritten floats)
uniform int bc6h_2p_depth(bc6h_enc_state state[])
{
    return min(state->fastSkipTreshold, 32); // part_list holds 32 partitions
}

// sdc patch 0006 (S2): rank indexes the cached PCA endpoints
float bc6h_enc_2p_part_fast(bc6h_enc_state state[], int qep[16], uint32 qblock[2], int part_id, uniform int rank)
{
    uint32 pattern = get_pattern(part_id);
    uniform int bits = 3;

    float ep[16];
    // sdc patch 0006 (S2): copy, ep_quant_dequant_bc6h overwrites ep
    for (uniform int i = 0; i < 16; i++) ep[i] = state->pca_ep_2p[rank * 16 + i];

    ep_quant_dequant_bc6h(state, qep, ep, 2);

    float total_err = bc6h_quant(state, qblock, bits, ep, pattern, 2); // sdc patch 0007 (S3)
    return bc6h_peak_guard(state, total_err, ep, qblock, pattern, bits);

}

// sdc patch 0007 (Q3): how many of the ranked partitions bc6h_enc_2p_list refines at the slow levels.
uniform const int Q3_N = 2;

// sdc patch 0007 (Q3): the bracket and the refine passes of one ranked partition, moved out of bc6h_enc_2p_list
// unchanged so that each kept candidate runs them. best_qep and best_qblock come in as the candidate's first
// quantisation and leave as its best; the return is its error.
inline float bc6h_refine_2p(bc6h_enc_state state[], int best_qep[16], uint32 best_qblock[2], float best_err, int best_part_id)
{
    uniform int bits = 3;
    uniform int pairs = 2;

    // sdc patch 0007 (Q2): the candidate's first quantisation (the ranking is not bracketed)
    float best_ep[24];
    // best_ep is scratch: the helper never reads ep, and the refine below refits its own
    best_err = bc6h_bracket_collapsed(state, best_qep, best_ep, best_qblock, best_err, get_pattern(best_part_id), best_part_id, pairs);

    // sdc patch 0007 (Q1): refit from the previous pass, as bc6h_enc_1p does since patch 0004 #3; refitting from the
    // best repeated a failed pass exactly
    uint32 cur_qblock[2];
    for (uniform int k = 0; k<2; k++) cur_qblock[k] = best_qblock[k];

    // refine
    uniform int refineIterations = state->refineIterations_2p;
    for (uniform int _ = 0; _<refineIterations; _++)
    {
        float ep[24];
        for (uniform int j = 0; j<pairs; j++)
        {
            int mask = get_pattern_mask(best_part_id, j);
            // sdc patch 0007 (astra #4): the decoder's weights; sdc patch 0007 (Q1): from the last pass
            bc6h_refit(state, &ep[j * 8], bits, cur_qblock, mask);
        }

        int qep[24];
        uint32 qblock[2];
        ep_quant_dequant_bc6h(state, qep, ep, 2);

        uint32 pattern = get_pattern(best_part_id);
        float err = bc6h_quant(state, qblock, bits, ep, pattern, pairs); // sdc patch 0007 (S3)
        err = bc6h_peak_guard(state, err, ep, qblock, pattern, bits);
        for (uniform int k = 0; k<2; k++) cur_qblock[k] = qblock[k]; // sdc patch 0007 (Q1)

        if (err<best_err)
        {
            for (uniform int i = 0; i<8 * pairs; i++) best_qep[i] = qep[i];
            for (uniform int k = 0; k<2; k++) best_qblock[k] = qblock[k];
            best_err = err;
        }
    }
    return best_err;
}

// sdc patch 0009 (NEIGH): records the candidate about to be coded into best_data (before bc6h_code_1p or bc6h_code_2p
// swaps its endpoints for the anchors), so the neighbour search can start from it
inline void bc6h_keep_winner(bc6h_enc_state state[], int qep[], uint32 qblock[2], int part_id, uniform int pairs)
{
    state->w_mode = state->mode;
    state->w_part = part_id;
    state->w_epb = state->epb;
    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
        state->w_qep[i * 4 + p] = qep[i * 4 + p];
    for (uniform int k = 0; k < 2; k++) state->w_qblock[k] = qblock[k];
}

void bc6h_enc_2p_list(bc6h_enc_state state[], int part_list[], uniform int part_count)
{
    if (part_count == 0) return;
    uniform int pairs = 2;

    int best_qep[24];
    uint32 best_qblock[2];
    int best_part_id = -1;
    // sdc patch 0007 (S4 guard): finite, see :54
    float best_err = 1e30f;

    // sdc patch 0007 (Q3): the `keep` lowest-error first quantisations, in ascending error. keep is 1 below the slow
    // levels, so they refine only the lowest, as before. Each slot starts empty and zeroed, so no slot is read before
    // it is written in the used channels.
    uniform int keep = 1;
    if (state->slow_mode) keep = min(Q3_N, part_count);
    int cand_qep[Q3_N * 16];
    uint32 cand_qblock[Q3_N * 2];
    int cand_part[Q3_N];
    float cand_err[Q3_N];
    for (uniform int c = 0; c < keep; c++)
    {
        for (uniform int i = 0; i<8 * pairs; i++) cand_qep[c * 16 + i] = 0;
        for (uniform int k = 0; k<2; k++) cand_qblock[c * 2 + k] = 0;
        cand_part[c] = -1;
        // sdc patch 0007 (S4 guard): finite, so the first compare err < cand_err reads no infinity; the largest
        // scored error is about 2e24 (bc6h_peak_guard), far below it, so the first candidate still takes slot 0
        cand_err[c] = 1e30f;
    }

    for (uniform int part = 0; part<part_count; part++)
    {
        int part_id = part_list[part] & 31;

        int qep[24];
        uint32 qblock[2];
        float err = bc6h_enc_2p_part_fast(state, qep, qblock, part_id, part); // sdc patch 0006 (S2): part is the rank

        // sdc patch 0007 (Q3): a lower error takes the slot and the old one moves on to the next slot, so an equal
        // error ranks behind the earlier one.
        for (uniform int c = 0; c < keep; c++)
        {
            if (err < cand_err[c])
            {
                for (uniform int i = 0; i<8 * pairs; i++)
                {
                    int t = cand_qep[c * 16 + i];
                    cand_qep[c * 16 + i] = qep[i];
                    qep[i] = t;
                }
                for (uniform int k = 0; k<2; k++)
                {
                    uint32 t = cand_qblock[c * 2 + k];
                    cand_qblock[c * 2 + k] = qblock[k];
                    qblock[k] = t;
                }
                int tp = cand_part[c];
                cand_part[c] = part_id;
                part_id = tp;
                float te = cand_err[c];
                cand_err[c] = err;
                err = te;
            }
        }
    }

    // sdc patch 0007 (Q3): each kept candidate gets the bracket and the refine passes. A later one replaces the best
    // only on a strictly lower error, so the lowest candidate's result is never lost.
    for (uniform int c = 0; c < keep; c++)
    {
        if (c == 0 || cand_part[c] >= 0)
        {
            float err = bc6h_refine_2p(state, &cand_qep[c * 16], &cand_qblock[c * 2], cand_err[c], cand_part[c]);

            if (err<best_err)
            {
                for (uniform int i = 0; i<8 * pairs; i++) best_qep[i] = cand_qep[c * 16 + i];
                for (uniform int k = 0; k<2; k++) best_qblock[k] = cand_qblock[c * 2 + k];
                best_part_id = cand_part[c];
                best_err = err;
            }
        }
    }

    if (best_err<state->best_err)
    {
        state->best_err = best_err;
        if (state->max_neigh) bc6h_keep_winner(state, best_qep, best_qblock, best_part_id, 2); // sdc patch 0009
        bc6h_code_2p(state->best_data, best_qep, best_qblock, best_part_id, state->mode);
    }
}

// sdc patch 0006 (S1, S2): the ranking and the PCA endpoints depend only on the block, so they are computed once per
// block (bc6h_setup) and once after a lift (bc6h_peak_retry), not once per mode
void bc6h_block_cache(bc6h_enc_state state[])
{
    block_segment_core(state->pca_ep_1p, state->block, -1, 3); // sdc patch 0006 (S2): every level reaches bc6h_enc_1p
    if (state->fastSkipTreshold <= 0) return; // sdc patch 0006 (S1): Veryfast has no two-region search

    float full_stats[15];
    compute_stats_masked(full_stats, state->block, -1, 3);

    for (uniform int part = 0; part < 32; part++)
    {
        int mask = get_pattern_mask(part, 0);
        float bound12 = block_pca_bound_split(state->block, mask, full_stats, 3);
        int bound = (int)(bound12);
        state->part_list[part] = part + bound * 64;
    }
    
    uniform int n = bc6h_2p_depth(state); // sdc patch 0006 (S2): the depth bc6h_enc_2p searches, from one helper
    partial_sort_list(state->part_list, 32, n);

    // sdc patch 0006 (S2): the endpoints of the n ranked partitions, the ones bc6h_enc_2p searches
    for (uniform int k = 0; k < n; k++)
    for (uniform int j = 0; j < 2; j++)
        block_segment_core(&state->pca_ep_2p[k * 16 + j * 8], state->block, get_pattern_mask(state->part_list[k] & 31, j), 3);
}

void bc6h_enc_2p(bc6h_enc_state state[])
{
    // sdc patch 0006 (S2): the depth, and the 32-partition bound of part_list, come from bc6h_2p_depth
    uniform int n = bc6h_2p_depth(state);
    bc6h_enc_2p_list(state, state->part_list, n); // sdc patch 0006 (S1): the list bc6h_block_cache ranked
}

void bc6h_enc_1p(bc6h_enc_state state[])
{
    float ep[8];
    // sdc patch 0006 (S2): copy, ep_quant_dequant_bc6h overwrites ep
    for (uniform int i = 0; i < 8; i++) ep[i] = state->pca_ep_1p[i];

    int qep[8];
    ep_quant_dequant_bc6h(state, qep, ep, 1);

    uint32 qblock[2];
    float err = bc6h_quant(state, qblock, 4, ep, 0, 1); // sdc patch 0007 (S3)
    err = bc6h_peak_guard(state, err, ep, qblock, 0, 4);
    // sdc patch 0007 (Q2): the next pass refits from the kept indices
    err = bc6h_bracket_collapsed(state, qep, ep, qblock, err, 0, 0, 1);

    // sdc patch 0004: keep the best of the first quantisation and every refinement (upstream submitted the last).
    // sdc patch 0007 (astra #4): each pass refits with the decoder's weights, not upstream's; the best-of keeps the
    // first quantisation, so the result is never worse than it.
    float best_err = err;
    int best_qep[8];
    uint32 best_qblock[2];
    for (uniform int i = 0; i < 8; i++) best_qep[i] = qep[i];
    for (uniform int k = 0; k < 2; k++) best_qblock[k] = qblock[k];

    // refine
    uniform int refineIterations = state->refineIterations_1p;
    for (uniform int i = 0; i<refineIterations; i++)
    {
        bc6h_refit(state, ep, 4, qblock, -1); // sdc patch 0007 (astra #4): the decoder's weights
        ep_quant_dequant_bc6h(state, qep, ep, 1);
        err = bc6h_quant(state, qblock, 4, ep, 0, 1); // sdc patch 0007 (S3)
        err = bc6h_peak_guard(state, err, ep, qblock, 0, 4);

        if (err < best_err) // sdc patch 0004
        {
            best_err = err;
            for (uniform int j = 0; j < 8; j++) best_qep[j] = qep[j];
            for (uniform int k = 0; k < 2; k++) best_qblock[k] = qblock[k];
        }
    }

    if (best_err < state->best_err) // sdc patch 0004: the best, not the last
    {
        state->best_err = best_err;
        if (state->max_neigh) bc6h_keep_winner(state, best_qep, best_qblock, -1, 1); // sdc patch 0009
        bc6h_code_1p(state->best_data, best_qep, best_qblock, state->mode);
    }
}

inline void compute_qbounds(bc6h_enc_state state[], float rgb_span[3])
{
    float bounds[8];
    for (uniform int p = 0; p < 3; p++)
    {
        float middle = (state->rgb_bounds[p] + state->rgb_bounds[3 + p]) / 2;

        bounds[  p] = middle - rgb_span[p] / 2;
        bounds[4+p] = middle + rgb_span[p] / 2;
    }

    ep_quant_bc6h(state->qbounds, bounds, state->epb, 1);
}

void compute_qbounds(bc6h_enc_state state[], float span)
{
    float rgb_span[3] = { span, span, span };
    compute_qbounds(state, rgb_span);
}

void compute_qbounds2(bc6h_enc_state state[], float span, int max_span_idx)
{
    float rgb_span[3] = { span, span, span };
    for (uniform int p = 0; p < 3; p++)
    {
        rgb_span[p] *= (p == max_span_idx) ? 2 : 1;
    }
    compute_qbounds(state, rgb_span);
}

// sdc patch 0006 (7a): the bounds of the last admitted selector, built once per encode
void bc6h_build_qbounds(bc6h_enc_state state[])
{
    if (state->q_wide < 0) compute_qbounds(state, state->q_span); // sdc patch 0006 (7a): no channel is doubled
    else compute_qbounds2(state, state->q_span, state->q_wide);
}

// sdc patch 0006 (S4): a lower bound on the error of every candidate of the current mode: each texel channel's squared
// distance to the unpacked qbounds window. Every endpoint a candidate uses is clamped to qbounds before it is unpacked
// (ep_quant_dequant_bc6h), and block_quant's interpolated value lies between the two endpoints, so each decoded texel
// channel lies inside [lo_p, hi_p] and its squared error is at least this distance.
// sdc patch 0007 (Q2): bc6h_bracket_collapsed, the other writer of a candidate's codes, clamps its pairs to qbounds
// too.
// sdc patch 0007 (S3): BC6H candidates are quantised by bc6h_block_quant, whose decoded value is block_quant's, so the
// bound holds for it too.
float bc6h_window_bound(bc6h_enc_state state[])
{
    if (state->value_mode)
    {
        // sdc patch 0008: the same bound with the ranking's weights, so it stays below every weighted error
        float wbound = 0;
        for (uniform int p = 0; p < 3; p++)
        {
            float lo_p = unpack_to_uf16(state->qbounds[p], state->epb);
            float hi_p = unpack_to_uf16(state->qbounds[4 + p], state->epb);
            for (uniform int k = 0; k < 16; k++)
            {
                float v = state->block[p * 16 + k];
                wbound += state->wgt[p * 16 + k] * sq(max(lo_p - v, 0.0f) + max(v - hi_p, 0.0f));
            }
        }
        return wbound;
    }
    float bound = 0;
    for (uniform int p = 0; p < 3; p++)
    {
        float lo_p = unpack_to_uf16(state->qbounds[p], state->epb);
        float hi_p = unpack_to_uf16(state->qbounds[4 + p], state->epb);
        for (uniform int k = 0; k < 16; k++)
        {
            float v = state->block[p * 16 + k];
            bound += sq(max(lo_p - v, 0.0f) + max(v - hi_p, 0.0f));
        }
    }
    return bound;
}

// sdc patch 0006 (S4): at the slow levels a mode whose window bound exceeds the best error so far cannot win, so the
// lane skips its encode. It is exact: the bound is below every candidate's error (bc6h_window_bound), and a candidate
// replaces the best only on a strictly lower error, so a skipped mode would not have replaced it; the slack covers
// float summation order. Nothing is skipped before the first candidate (see the guard below). A guarded block (peak
// mode, peak_k >= 0) is scored against orig by bc6h_peak_guard, so the bound does not apply there; peak_mode is
// uniform and tested first because peak_k is written only in peak mode. The if is varying: a skipped lane is masked
// off, and the gang skips the call only when every lane skips.
// sdc patch 0007 (astra #6): the test on a bound the caller computed.
bool bc6h_mode_cannot_win(bc6h_enc_state state[], float bound)
{
    // sdc patch 0006 (S4): nothing prunes before the first candidate.
    // sdc patch 0007 (S4 guard): best_err starts at the finite 1e30f (upstream's 1e99 is +inf in float, which the
    // first-candidate rule err < best_err would rely on under fast-math), so no infinity is read here or in the
    // compares against best_err. Every scored error is far below 1e30f (the largest, bc6h_peak_guard's
    // (terr + 1) * 1e13f, is about 2e24), so the first candidate always wins, and best_err < 1e30f means exactly
    // that a candidate has been scored. A change to that guard scale must keep it below 1e30f.
    bool prune = state->best_err < 1e30f && bound > state->best_err * (1 + 1e-4f) + 1;
    if (state->peak_mode) { if (state->peak_k >= 0) prune = false; }
    return prune;
}

bool bc6h_mode_cannot_win(bc6h_enc_state state[])
{
    if (!state->slow_mode) return false;
    // sdc patch 0007 (astra #6): the test moved to the overload above.
    return bc6h_mode_cannot_win(state, bc6h_window_bound(state));
}

void bc6h_test_mode(bc6h_enc_state state[], uniform int mode, uniform bool enc, uniform float margin)
{
    uniform int mode_bits = get_mode_bits(mode);
    uniform float span = get_span(mode);
    float max_span = state->max_span;
    int max_span_idx = state->max_span_idx;

    if (mode >= 10 || mode <= 1 || mode == 5 || mode == 9)
    {
        if (max_span * margin > span) return;
    }
    else
    {
        // sdc patch 0007 (Q4): the doubled-window modes (2-4 and 6-8) give the widest channel twice the window
        // and the other two channels the single span. The gate therefore tests the widest channel against
        // 2 * span and the next widest against span. It only admits more blocks (compute_qbounds2 keeps the
        // narrow bounds on the other two channels). The slow levels pass margin 0 and never return here.
        float second_span = 0;
        for (uniform int p = 0; p < 3; p++)
        {
            float sp = state->rgb_bounds[3+p] - state->rgb_bounds[p];
            if (p != max_span_idx) second_span = max(second_span, sp);
        }
        if (max_span * margin > 2 * span || second_span * margin > span) return;
    }

    if (mode >= 10)
    {
        state->epb = mode_bits;
        state->mode = mode;

        state->q_span = span; // sdc patch 0006 (7a): record, build in bc6h_build_qbounds
        state->q_wide = -1;
        if (enc)
        {
            bc6h_build_qbounds(state);
            // sdc patch 0006 (S4): the slow levels skip a mode that cannot win
            if (!bc6h_mode_cannot_win(state)) bc6h_enc_1p(state);
        }
    }
    else if (mode <= 1 || mode == 5 || mode == 9)
    {
        state->epb = mode_bits;
        state->mode = mode;

        state->q_span = span; // sdc patch 0006 (7a)
        state->q_wide = -1;
        if (enc)
        {
            bc6h_build_qbounds(state);
            if (!bc6h_mode_cannot_win(state)) bc6h_enc_2p(state); // sdc patch 0006 (S4)
        }
    }
    else
    {
        state->epb = mode_bits;
        state->mode = mode + max_span_idx;       
        
        state->q_span = span; // sdc patch 0006 (7a)
        state->q_wide = max_span_idx;
        if (enc && state->slow_mode)
        {
            // sdc patch 0007 (astra #6): the widest channel is not always the one to widen. Two channels with close
            // spans can both overflow the single window: widening the one with a few far outliers leaves the other's
            // two clusters clipped, while widening that one clips only the outliers. At the slow levels each of the
            // other two channels' variants gets the S4 window bound on its own bounds; on lanes where the lower one is
            // below the widest variant's bound, that variant (mode + alt, q_wide = alt and its bounds rebuilt by
            // bc6h_build_qbounds) runs one extra two-region search and competes through best_err. The widest
            // variant's bound is taken before the loop overwrites qbounds, and a lane S4 pruned for the widest variant
            // can still qualify. Cost per family and block: two more bounds of 48 terms per lane, up to three for the
            // gang when its lanes disagree on max_span_idx, plus the extra search on qualifying lanes (the gang skips
            // it when no lane qualifies). Nothing reads mode, q_wide or qbounds before the next bc6h_test_mode call
            // sets its own.
            bc6h_build_qbounds(state);
            float wide_bound = bc6h_window_bound(state);
            if (!bc6h_mode_cannot_win(state, wide_bound)) bc6h_enc_2p(state);
            int alt = max_span_idx;
            float alt_bound = wide_bound;
            for (uniform int c = 0; c < 3; c++)
            {
                if (c != max_span_idx)
                {
                    compute_qbounds2(state, span, c);
                    float bound = bc6h_window_bound(state);
                    if (bound < alt_bound)
                    {
                        alt = c;
                        alt_bound = bound;
                    }
                }
            }
            if (alt != max_span_idx)
            {
                state->mode = mode + alt;
                state->q_wide = alt;
                bc6h_build_qbounds(state);
                if (!bc6h_mode_cannot_win(state, alt_bound)) bc6h_enc_2p(state);
            }
        }
        else if (enc)
        {
            bc6h_build_qbounds(state);
            if (!bc6h_mode_cannot_win(state)) bc6h_enc_2p(state); // sdc patch 0006 (S4)
        }
    }
}

//////////////////////////
// BC6H bitstream coding

int bit_at(int v, uniform int pos)
{
    return (v >> pos) & 1;
}

uint32 reverse_bits(uint32 v, uniform int bits)
{
    if (bits == 2)
    {
        return (v >> 1) + (v & 1) * 2;
    }
    if (bits == 6)
    {
        v = (v & 0x5555) * 2 + ((v >> 1) & 0x5555);
        return (v >> 4) + ((v >> 2) & 3) * 4 + (v & 3) * 16;
    }
    else
    {
        assert(false);
    }
}

void bc6h_pack(uint32 packed[], int qep[], int mode)
{
    if (mode == 0)
    {
        int pred_qep[16];
        for (uniform int p = 0; p < 3; p++)
        {
            pred_qep[     p] = qep[p];
            pred_qep[ 4 + p] = (qep[ 4 + p] - qep[p]) & 31;
            pred_qep[ 8 + p] = (qep[ 8 + p] - qep[p]) & 31;
            pred_qep[12 + p] = (qep[12 + p] - qep[p]) & 31;
        }

        for (uniform int i = 1; i < 4; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(       qep[i * 4 + p] - qep[p] <= 15);
            assert(-16 <= qep[i * 4 + p] - qep[p]);
        }
        
        /*
            g2[4], b2[4], b3[4], 
            r0[9:0], 
            g0[9:0], 
            b0[9:0], 
            r1[4:0], g3[4], g2[3:0],
            g1[4:0], b3[0], g3[3:0], 
            b1[4:0], b3[1], b2[3:0], 
            r2[4:0], b3[2], 
            r3[4:0], b3[3]
        */

        uint32 pqep[10];

        pqep[4] = pred_qep[4] + (pred_qep[ 8 + 1] & 15) * 64;
        pqep[5] = pred_qep[5] + (pred_qep[12 + 1] & 15) * 64;
        pqep[6] = pred_qep[6] + (pred_qep[ 8 + 2] & 15) * 64;

        pqep[4] += bit_at(pred_qep[12 + 1], 4) << 5;
        pqep[5] += bit_at(pred_qep[12 + 2], 0) << 5;
        pqep[6] += bit_at(pred_qep[12 + 2], 1) << 5;

        pqep[8] = pred_qep[ 8] + bit_at(pred_qep[12 + 2], 2) * 32;
        pqep[9] = pred_qep[12] + bit_at(pred_qep[12 + 2], 3) * 32;

        packed[0] = get_mode_prefix(0); 
        packed[0] += bit_at(pred_qep[ 8 + 1], 4) << 2;
        packed[0] += bit_at(pred_qep[ 8 + 2], 4) << 3;
        packed[0] += bit_at(pred_qep[12 + 2], 4) << 4;

        packed[1] = (pred_qep[2] << 20) + (pred_qep[1] << 10) + pred_qep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (pqep[9] << 6) + pqep[8];
    }
    else if (mode == 1)
    {
        int pred_qep[16];
        for (uniform int p = 0; p < 3; p++)
        {
            pred_qep[     p] = qep[p];
            pred_qep[ 4 + p] = (qep[ 4 + p] - qep[p]) & 63;
            pred_qep[ 8 + p] = (qep[ 8 + p] - qep[p]) & 63;
            pred_qep[12 + p] = (qep[12 + p] - qep[p]) & 63;
        }

        for (uniform int i = 1; i < 4; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(       qep[i * 4 + p] - qep[p] <= 31);
            assert(-32 <= qep[i * 4 + p] - qep[p]);
        }
        
        /*
            g2[5], g3[4], g3[5], 
            r0[6:0], b3[0], b3[1], b2[4], 
            g0[6:0], b2[5], b3[2], g2[4], 
            b0[6:0], b3[3], b3[5], b3[4], 
            r1[5:0], g2[3:0], 
            g1[5:0], g3[3:0], 
            b1[5:0], b2[3:0], 
            r2[5:0], 
            r3[5:0]
        */

        uint32 pqep[8];

        pqep[0] = pred_qep[0];
        pqep[0] += bit_at(pred_qep[12 + 2], 0) << 7;
        pqep[0] += bit_at(pred_qep[12 + 2], 1) << 8;
        pqep[0] += bit_at(pred_qep[ 8 + 2], 4) << 9;

        pqep[1] = pred_qep[1];
        pqep[1] += bit_at(pred_qep[ 8 + 2], 5) << 7;
        pqep[1] += bit_at(pred_qep[12 + 2], 2) << 8;
        pqep[1] += bit_at(pred_qep[ 8 + 1], 4) << 9;

        pqep[2] = pred_qep[2];
        pqep[2] += bit_at(pred_qep[12 + 2], 3) << 7;
        pqep[2] += bit_at(pred_qep[12 + 2], 5) << 8;
        pqep[2] += bit_at(pred_qep[12 + 2], 4) << 9;

        pqep[4] = pred_qep[4] + (pred_qep[ 8 + 1] & 15) * 64;
        pqep[5] = pred_qep[5] + (pred_qep[12 + 1] & 15) * 64;
        pqep[6] = pred_qep[6] + (pred_qep[ 8 + 2] & 15) * 64;

        packed[0] = get_mode_prefix(1); 
        packed[0] += bit_at(pred_qep[ 8 + 1], 5) << 2;
        packed[0] += bit_at(pred_qep[12 + 1], 4) << 3;
        packed[0] += bit_at(pred_qep[12 + 1], 5) << 4;

        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (pred_qep[12] << 6) + pred_qep[8];
    }
    else if (mode == 2 || mode == 3 || mode == 4)
    {
        /*
            r0[9:0], g0[9:0], b0[9:0], 
            r1[3:0], xx[y], xx[y], g2[3:0], 
            g1[3:0], xx[y], xx[y], g3[3:0], 
            b1[3:0], xx[y], xx[y], b2[3:0], 
            r2[3:0], xx[y], xx[y], 
            r3[3:0], xx[y], xx[y]
        */

        int dqep[16];
        for (uniform int p = 0; p < 3; p++)
        {
            int mask = 15;
            if (p == mode - 2) mask = 31;
            dqep[p] = qep[p];
            dqep[ 4 + p] = (qep[ 4 + p] - qep[p]) & mask;
            dqep[ 8 + p] = (qep[ 8 + p] - qep[p]) & mask;
            dqep[12 + p] = (qep[12 + p] - qep[p]) & mask;
        }

        for (uniform int i = 1; i < 4; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            int bits = 4;
            if (p == mode - 2) bits = 5;
            assert(                qep[i * 4 + p] - qep[p] <= (1<<bits)/2 - 1);
            assert(-(1<<bits)/2 <= qep[i * 4 + p] - qep[p]);
        }
        
        uint32 pqep[10];

        pqep[0] = dqep[0] & 1023;
        pqep[1] = dqep[1] & 1023;
        pqep[2] = dqep[2] & 1023;

        pqep[4] = dqep[4] + (dqep[ 8 + 1] & 15) * 64;
        pqep[5] = dqep[5] + (dqep[12 + 1] & 15) * 64;
        pqep[6] = dqep[6] + (dqep[ 8 + 2] & 15) * 64;

        pqep[8] = dqep[8];
        pqep[9] = dqep[12];

        if (mode == 2)
        {
            /*
                r0[9:0], g0[9:0], b0[9:0], 
                r1[3:0], r1[4],  r0[10], g2[3:0], 
                g1[3:0], g0[10], b3[0],  g3[3:0], 
                b1[3:0], b0[10], b3[1],  b2[3:0], 
                r2[3:0], r2[4],  b3[2], 
                r3[3:0], r3[4],  b3[3]
            */

            packed[0] = get_mode_prefix(2);

            //
            pqep[5] += bit_at(dqep[0 + 1], 10) << 4;
            pqep[6] += bit_at(dqep[0 + 2], 10) << 4;
            //
            //

            pqep[4] += bit_at(dqep[0 + 0], 10) << 5;
            pqep[5] += bit_at(dqep[12 + 2], 0) << 5;
            pqep[6] += bit_at(dqep[12 + 2], 1) << 5;
            pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
            pqep[9] += bit_at(dqep[12 + 2], 3) << 5;
        }
        if (mode == 3)
        {
            /*
                r0[9:0], g0[9:0], b0[9:0], 
                r1[3:0], r0[10], g3[4],  g2[3:0], 
                g1[3:0], g1[4],  g0[10], g3[3:0], 
                b1[3:0], b0[10], b3[1],  b2[3:0], 
                r2[3:0], b3[0],  b3[2], 
                r3[3:0], g2[4],  b3[3]
            */

            packed[0] = get_mode_prefix(3);

            pqep[4] += bit_at(dqep[0 + 0], 10) << 4;
            //
            pqep[6] += bit_at(dqep[0 + 2], 10) << 4;
            pqep[8] += bit_at(dqep[12 + 2], 0) << 4;
            pqep[9] += bit_at(dqep[ 8 + 1], 4) << 4;

            pqep[4] += bit_at(dqep[12 + 1], 4) << 5;
            pqep[5] += bit_at(dqep[0 + 1], 10) << 5;
            pqep[6] += bit_at(dqep[12 + 2], 1) << 5;
            pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
            pqep[9] += bit_at(dqep[12 + 2], 3) << 5;
        }
        if (mode == 4)
        {
            /*
                r0[9:0], g0[9:0], b0[9:0], 
                r1[3:0], r0[10], b2[4],  g2[3:0], 
                g1[3:0], g0[10], b3[0],  g3[3:0], 
                b1[3:0], b1[4],  b0[10], b2[3:0], 
                r2[3:0], b3[1],  b3[2], 
                r3[3:0], b3[4],  b3[3]
            */

            packed[0] = get_mode_prefix(4);

            pqep[4] += bit_at(dqep[0 + 0], 10) << 4;
            pqep[5] += bit_at(dqep[0 + 1], 10) << 4;
            //
            pqep[8] += bit_at(dqep[12 + 2], 1) << 4;
            pqep[9] += bit_at(dqep[12 + 2], 4) << 4;

            pqep[4] += bit_at(dqep[ 8 + 2], 4) << 5;
            pqep[5] += bit_at(dqep[12 + 2], 0) << 5;
            pqep[6] += bit_at(dqep[0 + 2], 10) << 5;
            pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
            pqep[9] += bit_at(dqep[12 + 2], 3) << 5;
        }

        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (pqep[9] << 6) + pqep[8];
    }
    else if (mode == 5)
    {
        int dqep[16];
        for (uniform int p = 0; p < 3; p++)
        {
            dqep[p] = qep[p];
            dqep[ 4 + p] = (qep[ 4 + p] - qep[p]) & 31;
            dqep[ 8 + p] = (qep[ 8 + p] - qep[p]) & 31;
            dqep[12 + p] = (qep[12 + p] - qep[p]) & 31;
        }

        for (uniform int i = 1; i < 4; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(       qep[i * 4 + p] - qep[p] <= 15);
            assert(-16 <= qep[i * 4 + p] - qep[p]);
        }
     
        /*
            r0[8:0], b2[4],
            g0[8:0], g2[4], 
            b0[8:0], b3[4], 
            r1[4:0], g3[4], g2[3:0],
            g1[4:0], b3[0], g3[3:0], 
            b1[4:0], b3[1], b2[3:0], 
            r2[4:0], b3[2], 
            r3[4:0], b3[3]
        */

        uint32 pqep[10];

        pqep[0] = dqep[0];
        pqep[1] = dqep[1];
        pqep[2] = dqep[2];
        pqep[4] = dqep[4] + (dqep[ 8 + 1] & 15) * 64;
        pqep[5] = dqep[5] + (dqep[12 + 1] & 15) * 64;
        pqep[6] = dqep[6] + (dqep[ 8 + 2] & 15) * 64;
        pqep[8] = dqep[8];
        pqep[9] = dqep[12];

        pqep[0] += bit_at(dqep[ 8 + 2], 4) << 9;
        pqep[1] += bit_at(dqep[ 8 + 1], 4) << 9;
        pqep[2] += bit_at(dqep[12 + 2], 4) << 9;
        
        pqep[4] += bit_at(dqep[12 + 1], 4) << 5;
        pqep[5] += bit_at(dqep[12 + 2], 0) << 5;
        pqep[6] += bit_at(dqep[12 + 2], 1) << 5;

        pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
        pqep[9] += bit_at(dqep[12 + 2], 3) << 5;

        packed[0] = get_mode_prefix(5); 

        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (pqep[9] << 6) + pqep[8];
    }
    else if (mode == 6 || mode == 7 || mode == 8)
    {
        /*
            r0[7:0], xx[y], b2[4],
            g0[7:0], xx[y], g2[4],
            b0[7:0], xx[y], b3[4],
            r1[4:0], xx[y], g2[3:0],
            g1[4:0], xx[y], g3[3:0],
            b1[4:0], xx[y], b2[3:0],
            r2[4:0], xx[y],
            r3[4:0], xx[y]
        */

        int dqep[16];
        for (uniform int p = 0; p < 3; p++)
        {
            int mask = 31;
            if (p == mode - 6) mask = 63;
            dqep[p] = qep[p];
            dqep[ 4 + p] = (qep[ 4 + p] - qep[p]) & mask;
            dqep[ 8 + p] = (qep[ 8 + p] - qep[p]) & mask;
            dqep[12 + p] = (qep[12 + p] - qep[p]) & mask;
        }

        for (uniform int i = 1; i < 4; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            int bits = 5;
            if (p == mode - 6) bits = 6;
            assert(                qep[i * 4 + p] - qep[p] <= (1<<bits)/2 - 1);
            assert(-(1<<bits)/2 <= qep[i * 4 + p] - qep[p]);
        }
        
        uint32 pqep[10];

        pqep[0] = dqep[0];
        pqep[0] += bit_at(dqep[ 8 + 2], 4) << 9;

        pqep[1] = dqep[1];
        pqep[1] += bit_at(dqep[ 8 + 1], 4) << 9;

        pqep[2] = dqep[2];
        pqep[2] += bit_at(dqep[12 + 2], 4) << 9;

        pqep[4] = dqep[4] + (dqep[ 8 + 1] & 15) * 64;
        pqep[5] = dqep[5] + (dqep[12 + 1] & 15) * 64;
        pqep[6] = dqep[6] + (dqep[ 8 + 2] & 15) * 64;

        pqep[8] = dqep[8];
        pqep[9] = dqep[12];

        if (mode == 6)
        {
            /*
                r0[7:0], g3[4], b2[4],
                g0[7:0], b3[2], g2[4],
                b0[7:0], b3[3], b3[4],
                r1[4:0], r1[5], g2[3:0],
                g1[4:0], b3[0], g3[3:0],
                b1[4:0], b3[1], b2[3:0],
                r2[5:0],
                r3[5:0]
            */

            packed[0] = get_mode_prefix(6);

            pqep[0] += bit_at(dqep[12 + 1], 4) << 8;
            pqep[1] += bit_at(dqep[12 + 2], 2) << 8;
            pqep[2] += bit_at(dqep[12 + 2], 3) << 8;
            //
            pqep[5] += bit_at(dqep[12 + 2], 0) << 5;
            pqep[6] += bit_at(dqep[12 + 2], 1) << 5;
            //
            //
        }
        if (mode == 7)
        {
            /*
                r0[7:0], b3[0], b2[4],
                g0[7:0], g2[5], g2[4],
                b0[7:0], g3[5], b3[4],
                r1[4:0], g3[4], g2[3:0],
                g1[4:0], g1[5], g3[3:0],
                b1[4:0], b3[1], b2[3:0],
                r2[4:0], b3[2],
                r3[4:0], b3[3]
            */

            packed[0] = get_mode_prefix(7);

            pqep[0] += bit_at(dqep[12 + 2], 0) << 8;
            pqep[1] += bit_at(dqep[ 8 + 1], 5) << 8;
            pqep[2] += bit_at(dqep[12 + 1], 5) << 8;
            pqep[4] += bit_at(dqep[12 + 1], 4) << 5;
            //
            pqep[6] += bit_at(dqep[12 + 2], 1) << 5;
            pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
            pqep[9] += bit_at(dqep[12 + 2], 3) << 5;
        }
        if (mode == 8)
        {
            /*
                r0[7:0], b3[1], b2[4],
                g0[7:0], b2[5], g2[4],
                b0[7:0], b3[5], b3[4],
                r1[4:0], g3[4], g2[3:0],
                g1[4:0], b3[0], g3[3:0],
                b1[4:0], b1[5], b2[3:0],
                r2[4:0], b3[2],
                r3[4:0], b3[3]
            */

            packed[0] = get_mode_prefix(8);

            pqep[0] += bit_at(dqep[12 + 2], 1) << 8;
            pqep[1] += bit_at(dqep[ 8 + 2], 5) << 8;
            pqep[2] += bit_at(dqep[12 + 2], 5) << 8;
            pqep[4] += bit_at(dqep[12 + 1], 4) << 5;
            pqep[5] += bit_at(dqep[12 + 2], 0) << 5;
            //
            pqep[8] += bit_at(dqep[12 + 2], 2) << 5;
            pqep[9] += bit_at(dqep[12 + 2], 3) << 5;
        }

        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (pqep[9] << 6) + pqep[8];
    }
    else if (mode == 9)
    {
        /*
            r0[5:0], g3[4], b3[0], b3[1], b2[4], // 10
            g0[5:0], g2[5], b2[5], b3[2], g2[4], // 10
            b0[5:0], g3[5], b3[3], b3[5], b3[4], // 10
            r1[5:0], g2[3:0],  // 10
            g1[5:0], g3[3:0],  // 10
            b1[5:0], b2[3:0],  // 10
            r2[5:0],  // 6
            r3[5:0]   // 6
        */

        uint32 pqep[10];

        pqep[0] = qep[0];
        pqep[0] += bit_at(qep[12 + 1], 4) << 6;
        pqep[0] += bit_at(qep[12 + 2], 0) << 7;
        pqep[0] += bit_at(qep[12 + 2], 1) << 8;
        pqep[0] += bit_at(qep[ 8 + 2], 4) << 9;

        pqep[1] = qep[1];
        pqep[1] += bit_at(qep[ 8 + 1], 5) << 6;
        pqep[1] += bit_at(qep[ 8 + 2], 5) << 7;
        pqep[1] += bit_at(qep[12 + 2], 2) << 8;
        pqep[1] += bit_at(qep[ 8 + 1], 4) << 9;

        pqep[2] = qep[2];
        pqep[2] += bit_at(qep[12 + 1], 5) << 6;
        pqep[2] += bit_at(qep[12 + 2], 3) << 7;
        pqep[2] += bit_at(qep[12 + 2], 5) << 8;
        pqep[2] += bit_at(qep[12 + 2], 4) << 9;

        pqep[4] = qep[4] + (qep[ 8 + 1] & 15) * 64;
        pqep[5] = qep[5] + (qep[12 + 1] & 15) * 64;
        pqep[6] = qep[6] + (qep[ 8 + 2] & 15) * 64;

        packed[0] = get_mode_prefix(9);
        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
        packed[3] = (qep[12] << 6) + qep[8];
    }
    else if (mode == 10)
    {
        // the only mode with nothing to do ~

        packed[0] = get_mode_prefix(10);
        packed[1] = (qep[2] << 20) + (qep[1] << 10) + qep[0];
        packed[2] = (qep[6] << 20) + (qep[5] << 10) + qep[4];
    }
    else if (mode == 11)
    {
        int dqep[8];
        for (uniform int p = 0; p < 3; p++)
        {
            dqep[p] = qep[p];
            dqep[4 + p] = (qep[4 + p] - qep[p]) & 511;
        }
            
        for (uniform int i = 1; i < 2; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(        qep[i * 4 + p] - qep[p] <= 255);
            assert(-256 <= qep[i * 4 + p] - qep[p]);
        }

        /*
            r0[9:0], g0[9:0], b0[9:0],
            r1[8:0], r0[10],
            g1[8:0], g0[10],
            b1[8:0], b0[10]
        */

        uint32 pqep[8];

        pqep[0] = dqep[0] & 1023;
        pqep[1] = dqep[1] & 1023;
        pqep[2] = dqep[2] & 1023;

        pqep[4] = dqep[4] + (dqep[0] >> 10) * 512;
        pqep[5] = dqep[5] + (dqep[1] >> 10) * 512;
        pqep[6] = dqep[6] + (dqep[2] >> 10) * 512;

        packed[0] = get_mode_prefix(11);
        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
    }    
    else if (mode == 12)
    {
        int dqep[8];
        for (uniform int p = 0; p < 3; p++)
        {
            dqep[p] = qep[p];
            dqep[4 + p] = (qep[4 + p] - qep[p]) & 255;
        }
            
        for (uniform int i = 1; i < 2; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(        qep[i * 4 + p] - qep[p] <= 127);
            assert(-128 <= qep[i * 4 + p] - qep[p]);
        }

        /*
            r0[9:0], g0[9:0], b0[9:0], 
            r1[7:0], r0[10:11], 
            g1[7:0], g0[10:11],
            b1[7:0], b0[10:11]
        */

        uint32 pqep[8];

        pqep[0] = dqep[0] & 1023;
        pqep[1] = dqep[1] & 1023;
        pqep[2] = dqep[2] & 1023;

        pqep[4] = dqep[4] + reverse_bits(dqep[0] >> 10, 2) * 256;
        pqep[5] = dqep[5] + reverse_bits(dqep[1] >> 10, 2) * 256;
        pqep[6] = dqep[6] + reverse_bits(dqep[2] >> 10, 2) * 256;

        packed[0] = get_mode_prefix(12);
        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
    }
    else if (mode == 13)
    {
        int dqep[8];
        for (uniform int p = 0; p < 3; p++)
        {
            dqep[p] = qep[p];
            dqep[4 + p] = (qep[4 + p] - qep[p]) & 15;
        }
            
        for (uniform int i = 1; i < 2; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            assert(      qep[i * 4 + p] - qep[p] <= 7);
            assert(-8 <= qep[i * 4 + p] - qep[p]);
        }

        /*
            r0[9:0], g0[9:0], b0[9:0],
            r1[3:0], r0[10:15],
            g1[3:0], g0[10:15],
            b1[3:0], b0[10:15]
        */

        uint32 pqep[8];

        pqep[0] = dqep[0] & 1023;
        pqep[1] = dqep[1] & 1023;
        pqep[2] = dqep[2] & 1023;

        pqep[4] = dqep[4] + reverse_bits(dqep[0] >> 10, 6) * 16;
        pqep[5] = dqep[5] + reverse_bits(dqep[1] >> 10, 6) * 16;
        pqep[6] = dqep[6] + reverse_bits(dqep[2] >> 10, 6) * 16;

        packed[0] = get_mode_prefix(13);
        packed[1] = (pqep[2] << 20) + (pqep[1] << 10) + pqep[0];
        packed[2] = (pqep[6] << 20) + (pqep[5] << 10) + pqep[4];
    }
    else
    {
        assert(false);
    }
}

void bc6h_code_2p(uint32 data[5], int qep[], uint32 qblock[2], int part_id, int mode)
{
	uniform int bits = 3;
    uniform int pairs = 2;
    uniform int channels = 3;

    int flips = bc7_code_apply_swap_mode01237(qep, qblock, 1, part_id);

	for (uniform int k=0; k<5; k++) data[k] = 0;
    uniform int pos = 0;

    uint32 packed[4];
    bc6h_pack(packed, qep, mode);

    // mode
    put_bits(data, &pos, 5, packed[0]);

    // endpoints
    put_bits(data, &pos, 30, packed[1]);
    put_bits(data, &pos, 30, packed[2]);
    put_bits(data, &pos, 12, packed[3]);
    
    // partition
    put_bits(data, &pos, 5, part_id);

    // quantized values
    bc7_code_qblock(data, &pos, qblock, bits, flips);
	bc7_code_adjust_skip_mode01237(data, 1, part_id);
}

void bc6h_code_1p(uint32 data[5], int qep[8], uint32 qblock[2], int mode)
{
    bc7_code_apply_swap_mode456(qep, 4, qblock, 4);

    for (uniform int k = 0; k<5; k++) data[k] = 0;
    uniform int pos = 0;

    uint32 packed[4];
    bc6h_pack(packed, qep, mode);

    // mode
    put_bits(data, &pos, 5, packed[0]);

    // endpoints
    put_bits(data, &pos, 30, packed[1]);
    put_bits(data, &pos, 30, packed[2]);
    
    // quantized values
    bc7_code_qblock(data, &pos, qblock, 4, 0);
}

//////////////////////////
//       BC6H core

// sdc patch 0001: min/max and span of the UF16 block (upstream's bc6h_setup tail, split out for the second pass).
void bc6h_bounds(bc6h_enc_state state[])
{
    for (uniform int p = 0; p < 3; p++)
    {
        state->rgb_bounds[p  ] = 0xFFFF;
        state->rgb_bounds[3+p] = 0;
    }

    for (uniform int p = 0; p < 3; p++)
    for (uniform int k = 0; k < 16; k++)
    {
        state->rgb_bounds[p  ] = min(state->rgb_bounds[p  ], state->block[p * 16 + k]);
        state->rgb_bounds[3+p] = max(state->rgb_bounds[3+p], state->block[p * 16 + k]);
    }

    state->max_span = 0;
    state->max_span_idx = 0;

    float rgb_span[3] = { 0, 0, 0 }; // sdc patch 0004: was rgb_span[0] (written and read out of bounds)
    for (uniform int p = 0; p < 3; p++)
    {
        rgb_span[p] = state->rgb_bounds[3+p] - state->rgb_bounds[p];
        if (rgb_span[p] > state->max_span)
        {
            state->max_span_idx = p;
            state->max_span = rgb_span[p];
        }
    }
}

void bc6h_setup(bc6h_enc_state state[])
{
    if (state->peak_mode)
    {
        // sdc patch 0001: the brightest texel, from the source half bits. Only a highlight is guarded: a peak at
        // least 32 times the block's geometric-mean luminance; otherwise peak_k = -1 and the block encodes as veryslow.
        state->peak_k = 0;
        state->peak_lum = -1;
        float lums[16];
        for (uniform int k = 0; k < 16; k++)
        {
            float lum = 0.2126f * half_to_float((unsigned int16)(int)state->block[k])
                      + 0.7152f * half_to_float((unsigned int16)(int)state->block[16 + k])
                      + 0.0722f * half_to_float((unsigned int16)(int)state->block[32 + k]);
            lums[k] = lum;
            if (lum > state->peak_lum)
            {
                state->peak_k = k;
                state->peak_lum = lum;
            }
        }
        // sdc patch 0007 (Q6): floor each texel at max(2^-12 of the peak, 1e-6), not 1e-6 alone: exact-black texels
        // pulled the geometric mean down 13.8 / 16 each and guarded blocks with no highlight; an all-black block keeps
        // the 1e-6 floor and stays unguarded.
        float lum_floor = max(state->peak_lum * (1.0f / 4096), 1e-6f);
        float log_sum = 0;
        for (uniform int k = 0; k < 16; k++) log_sum += log(max(lums[k], lum_floor));
        if (log(max(state->peak_lum, 1e-6f)) - log_sum / 16 < log(32.0f)) state->peak_k = -1;
    }

    if (state->value_mode)
    {
        // sdc patch 0008: from the source half bits, before the UF16 conversion. Subnormals share exponent 1's
        // step.
        int emax = 1;
        for (uniform int i = 0; i < 48; i++) emax = max(emax, (((int)state->block[i]) >> 10) & 31);
        for (uniform int i = 0; i < 48; i++)
        {
            int e = max((((int)state->block[i]) >> 10) & 31, 1);
            state->wgt[i] = floatbits((unsigned int)((127 + 2 * (e - emax)) << 23)); // 2^(2(e - emax)), >= 2^-60
        }
    }

    // uf16 conversion
    for (uniform int p = 0; p < 3; p++)
    for (uniform int k = 0; k < 16; k++)
    {
        // sdc patch 0007 (Q5): aim at the centre of the half code's decode range [64h/31, 64(h+1)/31), not its
        // bottom edge
        state->block[p * 16 + k] = (state->block[p * 16 + k] + 0.5f) / 31 * 64;
    }

    if (state->peak_mode)
    {
        for (uniform int i = 0; i < 48; i++) state->orig[i] = state->block[i]; // sdc patch 0001
    }

    bc6h_bounds(state);

    bc6h_block_cache(state); // sdc patch 0006 (S1, S2): once per block
}

void bc6h_search_slow(bc6h_enc_state state[])
{
    bc6h_test_mode(state, 0, true, 0);
    bc6h_test_mode(state, 1, true, 0);
    bc6h_test_mode(state, 2, true, 0);
    bc6h_test_mode(state, 5, true, 0);
    bc6h_test_mode(state, 6, true, 0);
    bc6h_test_mode(state, 9, true, 0);
    bc6h_test_mode(state, 10, true, 0);
    bc6h_test_mode(state, 11, true, 0);
    bc6h_test_mode(state, 12, true, 0);
    bc6h_test_mode(state, 13, true, 0);
}

// sdc patch 0001: a guarded block searches again with every channel lifted to at least 2^-12 of its texel's largest
// channel (12 stops = 12 * 1024 half codes), so exact-zero channels (RGBE sources) no longer dominate the fit.
// bc6h_peak_guard ranks both passes against the unlifted block, so the better of the two is kept.
void bc6h_peak_retry(bc6h_enc_state state[])
{
    if (state->peak_k >= 0)
    {
        float err0 = state->best_err;
        uint32 data0[5];
        for (uniform int i = 0; i < 5; i++) data0[i] = state->best_data[i];

        bool lifted = false; // sdc patch 0006 (Q6 skip-retry): true once the lift raises any channel, per lane
        for (uniform int k = 0; k < 16; k++)
        {
            float m = max(state->block[k], max(state->block[16 + k], state->block[32 + k]));
            // sdc patch 0007 (astra #5): below half 0.25, 12 exponent steps leave the normal range: take 2^-12 of
            // the value as a subnormal half code instead.
            float hm = max(round(m * (31.0f / 64) - 0.5f), 0.0f);
            float hlo = round(half_to_float((unsigned int16)(int)hm) * 4096);
            float lo = (hm >= 0x3400) ? m - 12 * 1024 * 64 / 31.0f : m - (hm - hlo) * 64 / 31.0f;
            // sdc patch 0006 (Q6 skip-retry): compare before the max below
            for (uniform int p = 0; p < 3; p++) if (lo > state->block[p * 16 + k]) lifted = true;
            for (uniform int p = 0; p < 3; p++) state->block[p * 16 + k] = max(state->block[p * 16 + k], lo);
        }
        // sdc patch 0006 (Q6 skip-retry): an unlifted block would repeat the identical search, and the retry keeps
        // its own result on a tie, which is the same data: skip it
        if (lifted)
        {
            bc6h_bounds(state);
            // sdc patch 0006 (S1, S2): the lift changed the block, rank and fit again (lifted lanes only)
            bc6h_block_cache(state);
            state->best_err = 1e30f; // sdc patch 0007 (S4 guard): finite "nothing scored yet", see bc6h_mode_cannot_win
            bc6h_search_slow(state);

            if (state->best_err > err0)
            {
                state->best_err = err0;
                for (uniform int i = 0; i < 5; i++) state->best_data[i] = data0[i];
            }
        }
    }
}

// sdc patch 0009 (NEIGH): the signed delta width in which the mode stores channel p of every endpoint after the first
// (bc6h_pack's asserts). Modes 9 and 10 store endpoints absolutely and never ask.
inline int bc6h_delta_bits(int mode, uniform int p)
{
    int b = 5; // modes 0 and 5
    if (mode == 1) b = 6;
    if (mode >= 2 && mode <= 4) b = (mode - 2 == p) ? 5 : 4;
    if (mode >= 6 && mode <= 8) b = (mode - 6 == p) ? 6 : 5;
    if (mode == 11) b = 9;
    if (mode == 12) b = 8;
    if (mode == 13) b = 4;
    return b;
}

// sdc patch 0009 (NEIGH): whether `mode` can store these codes with these indices. bc6h_code_1p and bc6h_code_2p swap
// a region's endpoints when its anchor index has its top bit set (the format stores the anchor without it); after
// those swaps every endpoint must lie within the mode's signed delta range of the first, as bc6h_pack asserts. The
// caller keeps every code within 0 .. 2^epb - 1.
bool bc6h_qep_fits(int qep[], uint32 qblock[2], uniform int pairs, int part_id, int mode)
{
    if (mode == 9 || mode == 10) return true; // absolute endpoints
    int s[16];
    for (uniform int i = 0; i < 2 * pairs; i++)
    for (uniform int p = 0; p < 3; p++)
        s[i * 4 + p] = qep[i * 4 + p];
    if (pairs == 1)
    {
        if ((qblock[0] & 15) >= 8)
        {
            for (uniform int p = 0; p < 3; p++)
            {
                int t = s[p];
                s[p] = s[4 + p];
                s[4 + p] = t;
            }
        }
    }
    else
    {
        int skips[3];
        get_skips(skips, part_id);
        for (uniform int j = 0; j < 2; j++)
        {
            int k0 = skips[j];
            uint32 word = (k0 < 8) ? qblock[0] : qblock[1];
            int q = (word >> ((k0 & 7) * 4)) & 15;
            if (q >= 4)
            {
                for (uniform int p = 0; p < 3; p++)
                {
                    int t = s[j * 8 + p];
                    s[j * 8 + p] = s[j * 8 + 4 + p];
                    s[j * 8 + 4 + p] = t;
                }
            }
        }
    }
    bool fits = true;
    for (uniform int p = 0; p < 3; p++)
    {
        int half_range = 1 << (bc6h_delta_bits(mode, p) - 1);
        for (uniform int i = 1; i < 2 * pairs; i++)
        {
            int d = s[i * 4 + p] - s[p];
            if (d < -half_range || d > half_range - 1) fits = false;
        }
    }
    return fits;
}

// sdc patch 0009 (NEIGH): the neighbour search of a winner with `pairs` regions (see bc6h_neigh).
void bc6h_neigh_sweep(bc6h_enc_state state[], uniform int pairs)
{
    static uniform const int deltas[4] = { -1, 1, -2, 2 };
    uniform int bits = (pairs == 2) ? 3 : 4; // index bits
    int epb = state->w_epb;
    int top = (1 << epb) - 1;
    int part_id = max(state->w_part, 0); // only two-region lanes read it
    uint32 pattern = 0;
    if (pairs == 2) pattern = get_pattern(part_id);
    int cur_qep[16];
    uint32 cur_qblock[2];
    for (uniform int i = 0; i < 16; i++) cur_qep[i] = state->w_qep[i];
    for (uniform int k = 0; k < 2; k++) cur_qblock[k] = state->w_qblock[k];
    float cur_err = state->best_err;
    bool active = true;
    for (uniform int sweep = 0; sweep < 4; sweep++)
    {
        bool kept = false;
        for (uniform int i = 0; i < 2 * pairs; i++)
        for (uniform int p = 0; p < 3; p++)
        {
            int start = cur_qep[i * 4 + p]; // each delta is taken from the code at the start of this channel's turn
            for (uniform int d = 0; d < 4; d++)
            {
                int v = start + deltas[d];
                if (active && v >= 0 && v <= top)
                {
                    int nqep[16];
                    for (uniform int m = 0; m < 16; m++) nqep[m] = cur_qep[m];
                    nqep[i * 4 + p] = v;
                    float nep[16];
                    ep_dequant_bc6h(nep, nqep, epb, pairs);
                    uint32 nqblock[2];
                    float err = bc6h_quant(state, nqblock, bits, nep, pattern, pairs);
                    if (err < cur_err && bc6h_qep_fits(nqep, nqblock, pairs, part_id, state->w_mode))
                    {
                        for (uniform int m = 0; m < 16; m++) cur_qep[m] = nqep[m];
                        for (uniform int k = 0; k < 2; k++) cur_qblock[k] = nqblock[k];
                        cur_err = err;
                        kept = true;
                    }
                }
            }
        }
        active = active && kept;
        if (!any(active)) break;
    }
    if (cur_err < state->best_err)
    {
        state->best_err = cur_err;
        for (uniform int m = 0; m < 16; m++) state->w_qep[m] = cur_qep[m];
        for (uniform int k = 0; k < 2; k++) state->w_qblock[k] = cur_qblock[k];
        if (pairs == 2) bc6h_code_2p(state->best_data, cur_qep, cur_qblock, part_id, state->w_mode);
        else bc6h_code_1p(state->best_data, cur_qep, cur_qblock, state->w_mode);
    }
}

// sdc patch 0009 (NEIGH): after the final pick, each endpoint channel of the winner in turn (region 0 A, 0 B, 1 A, 1 B;
// R, G, B) tries the deltas -1, +1, -2, +2 in the quantised domain. Each candidate is re-indexed through bc6h_quant and
// scored with the level's (value-weighted) error, and kept only on a strictly lower error and when the mode can still
// store it after the anchor swaps (bc6h_qep_fits). Sweeps repeat until one keeps nothing, at most 4; then the winner is
// repacked. Only max_value runs it; it has no peak mode, so no texel was lifted and the peak guard never applies.
void bc6h_neigh(bc6h_enc_state state[])
{
    if (state->w_part < 0) bc6h_neigh_sweep(state, 1);
    else bc6h_neigh_sweep(state, 2);
}

inline void CompressBlockBC6H_core(bc6h_enc_state state[])
{
    bc6h_setup(state);

    if (state->slow_mode)
    {
        bc6h_search_slow(state);
        if (state->peak_mode) bc6h_peak_retry(state);
        if (state->max_neigh) bc6h_neigh(state); // sdc patch 0009 (NEIGH): after the final pick
    }
    else
    {        
        if (state->fastSkipTreshold > 0)
        {
            bc6h_test_mode(state, 9, false, 0);
            if (state->fast_mode) bc6h_test_mode(state, 1, false, 1);
            bc6h_test_mode(state, 6, false, 1 / 1.2);
            bc6h_test_mode(state, 5, false, 1 / 1.2);
            bc6h_test_mode(state, 0, false, 1 / 1.2);
            bc6h_test_mode(state, 2, false, 1);

            bc6h_build_qbounds(state); // sdc patch 0006 (7a): the bounds of the last admitted selector, built once
            bc6h_enc_2p(state);
            if (!state->fast_mode) bc6h_test_mode(state, 1, true, 0);
        }

        bc6h_test_mode(state, 10, false, 0);
        bc6h_test_mode(state, 11, false, 1);
        bc6h_test_mode(state, 12, false, 1);
        bc6h_test_mode(state, 13, false, 1);
        bc6h_build_qbounds(state); // sdc patch 0006 (7a)
        bc6h_enc_1p(state);
    } 
}

void bc6h_enc_copy_settings(bc6h_enc_state state[], uniform bc6h_enc_settings settings[])
{
    state->slow_mode = settings->slow_mode;
    state->fast_mode = settings->fast_mode;
    state->fastSkipTreshold = settings->fastSkipTreshold & 0xFFFF; // sdc patch 0008: bits 16 and 17 are the value-metric flags; sdc patch 0009: bit 23 is the max discriminator
    state->refineIterations_1p = settings->refineIterations_1p;
    state->refineIterations_2p = settings->refineIterations_2p;
    state->peak_mode = settings->slow_mode && settings->fast_mode; // sdc patch 0001
    state->value_mode = (settings->fastSkipTreshold & 0x30000) != 0; // sdc patch 0008
    state->value_refit = (settings->fastSkipTreshold & 0x20000) != 0; // sdc patch 0008 (v2)
    uniform bool max_mode = (settings->fastSkipTreshold & 0x800000) != 0; // sdc patch 0009
    state->max_neigh = max_mode && state->value_mode && !state->peak_mode; // sdc patch 0009: max_value
}

inline void CompressBlockBC6H(uniform rgba_surface src[], int xx, uniform int yy, uniform uint8 dst[], uniform bc6h_enc_settings settings[])
{
    bc6h_enc_state _state;
    varying bc6h_enc_state* uniform state = &_state;

    bc6h_enc_copy_settings(state, settings);
    load_block_interleaved_16bit(state->block, src, xx, yy);
    state->best_err = 1e30f; // sdc patch 0007 (S4 guard): finite "nothing scored yet", see bc6h_mode_cannot_win

    CompressBlockBC6H_core(state);

    store_data(dst, src->width, xx, yy, state->best_data, 4);
}

export void CompressBlocksBC6H_ispc(uniform rgba_surface src[], uniform uint8 dst[], uniform bc6h_enc_settings settings[])
{
    for (uniform int yy = 0; yy<src->height / 4; yy++)
    foreach(xx = 0 ... src->width / 4)
    {
        CompressBlockBC6H(src, xx, yy, dst, settings);
    }
}

///////////////////////////////////////////////////////////
//                 BC6H Max refine (Tessalith, Note NN)
//
// Ports crates/rrefine's unsigned BC6H search (plan 3.4-bc6h-ispc-refine D1 and D4). Its tests measure the output
// equal to rrefine's on SSE2, AVX2 and AVX-512; a difference would be reported with its quality effect, not refused
// (BI-C8). The value metric is integer arithmetic (the re-index's double pre-select, D11, only ranks entries); the
// HDR and luminance sums and the pre-select's double sums keep Rust's order and association; every inexact product
// feeding an add or subtract, and each of the pre-select's squares and partial sums, passes bc6r_bar or bc6r_barf,
// which OR the export's fp_barrier (the host always passes 0) into its bits: an identity the compiler cannot prove,
// so the backend cannot fuse the product into an FMA on AVX2 and AVX-512 as it otherwise does, nor reassociate a
// barred sum. No floating-point division, sqrt, rcp, rsqrt or stdlib half conversion.

// One per block, 112 bytes, no implicit padding (the shim and the Rust mirror assert the layout).
struct bc6h_refine_probe
{
    uint64 value_err[2];   // value metric, u128 as (low, high), in units of 2^-64
    double hdr_err;        // HDR metric
    float floor[16];       // guard floors (0 on non-qualifying texels)
    float max_floor;
    uint32 status;         // 0 ok, 1 the base does not unpack
    uint8 repacked[16];    // pack(unpack(base))
};

inline double bc6r_bar(double p, uniform int64 fp_barrier)
{
    return doublebits(intbits(p) | (uniform unsigned int64)fp_barrier);
}

inline float bc6r_barf(float p, uniform int64 fp_barrier)
{
    return floatbits(intbits(p) | (uniform unsigned int32)fp_barrier);
}

// binary16 bits to f32, exact, from the bits alone.
inline float bc6r_h2f(uint32 h)
{
    uint32 e = (h >> 10) & 0x1F;
    uint32 m = h & 0x3FF;
    uint32 bits = ((e + 112) << 23) | (m << 13);
    if (e == 31) bits = 0x7F800000 | (m << 13);
    if (e == 0)
    {
        // m * 2^-24: converting m is exact, and taking 24 from that float's exponent stays normal.
        bits = 0;
        if (m != 0) bits = intbits((float)(int32)m) - (24 << 23);
    }
    return floatbits(((h & 0x8000) << 16) | bits);
}

// |d| in units of 2^-32 for an f32 d on the 2^-32 grid: with the 24-bit significand (implicit bit included) and the
// biased exponent e, |d| = significand * 2^(e - 150), so the shift is left by e - 118 or right by 118 - e; on the grid
// the right shift drops only zero bits. Widened to 64 bits first: the left shift reaches 32 (|d| < 2^24). Both shift
// counts stay below 64 on every lane; zero (and the off-grid subnormals) come out 0.
inline uint64 bc6r_units(float d)
{
    uint32 bits = intbits(d) & 0x7FFFFFFF;
    uint32 e = bits >> 23;
    uint64 significand = (uint64)((bits & 0x7FFFFF) | 0x800000);
    uint32 left = e >= 118 ? min(e - 118, (uniform uint32)63) : 0;
    uint32 right = e >= 118 ? 0 : min(118 - e, (uniform uint32)63);
    return (significand << left) >> right;
}

// acc += m * m for m < 2^56, acc a u128 (low, high): 32-bit halves, so every product fits 64 bits.
inline void bc6r_add_square(uint64 acc[2], uint64 m)
{
    uint64 lo = (m << 32) >> 32;
    uint64 hi = m >> 32;
    uint64 cross = lo * hi; // below 2^56, counted twice at 2^32
    uint64 lo2 = lo * lo;
    uint64 low = lo2 + (cross << 33);
    uint64 high = hi * hi + (cross >> 31) + (low < lo2 ? (uint64)1 : (uint64)0);
    uint64 sum = acc[0] + low;
    acc[1] = acc[1] + high + (sum < acc[0] ? (uint64)1 : (uint64)0);
    acc[0] = sum;
}

// One texel of rrefine's Grid value metric (metric.rs InRange::texel) added to acc, channels R, G, B: s the scaled
// source, d the decode's halves (at most 0x7BFF).
inline void bc6r_value_texel(uint64 acc[2], const float s[], const uint32 d[], uniform int64 fp_barrier)
{
    for (uniform int c = 0; c < 3; c++)
    {
        // h2f(d) * 255 is exact (at most 19 significant bits); the barrier only keeps the subtraction a subtraction.
        float scaled = bc6r_barf(bc6r_h2f(d[c]) * 255.0f, fp_barrier);
        bc6r_add_square(acc, bc6r_units(s[c] - scaled));
    }
}

// One texel of rrefine's HDR metric (metric.rs Hdr::texel): exposures outer, channels inner, one running f64 sum from
// 0. tones: half-major, 13 exposures per half; s and d are halves (at most 0x7BFF).
inline double bc6r_hdr_texel(uniform const double tones[], const uint32 s[], const uint32 d[],
    uniform int64 fp_barrier)
{
    double acc = 0;
    for (uniform int x = 0; x < 13; x++)
        for (uniform int c = 0; c < 3; c++)
        {
            double diff = tones[s[c] * 13 + x] - tones[d[c] * 13 + x];
            acc = acc + bc6r_bar(diff * diff, fp_barrier);
        }
    return acc;
}

// rrefine's luminance (guard.rs lum): three f32 products added left to right.
inline float bc6r_lum(const uint32 rgb[], uniform int64 fp_barrier)
{
    float r = bc6r_barf(0.2126f * bc6r_h2f(rgb[0]), fp_barrier);
    float g = bc6r_barf(0.7152f * bc6r_h2f(rgb[1]), fp_barrier);
    float b = bc6r_barf(0.0722f * bc6r_h2f(rgb[2]), fp_barrier);
    return (r + g) + b;
}

// rrefine's guard floors (guard.rs PeakGuard::from_mask) of decode dec against source src: on a texel of qmask the
// lower of the two luminances, else 0. Returns the max floor, the lower of dec's peak luminance and mip_peak.
inline float bc6r_floors(float floors[16], const uint32 src[], const uint32 dec[], uint32 qmask,
    uniform float mip_peak, uniform int64 fp_barrier)
{
    float peak = 0;
    for (uniform int t = 0; t < 16; t++)
    {
        float base = bc6r_lum(&dec[3 * t], fp_barrier);
        peak = max(peak, base);
        floors[t] = 0;
        if (((qmask >> t) & 1) != 0) floors[t] = min(base, bc6r_lum(&src[3 * t], fp_barrier));
    }
    return min(peak, mip_peak);
}

// The RGB halves of block xx of the 4-row band, texel-major.
inline void bc6r_load(uint32 h[48], uniform rgba_surface* uniform src, int xx)
{
    for (uniform int y = 0; y < 4; y++)
    {
        uniform uint16* uniform row = (uniform uint16* uniform)&src->ptr[y * src->stride];
        for (uniform int x = 0; x < 4; x++)
            for (uniform int c = 0; c < 3; c++)
                h[3 * (4 * y + x) + c] = row[(xx * 4 + x) * 4 + c];
    }
}

// Metric probe (tests; ships in the objects): per block of the 4-row band, the value error of value_src against dec
// (skipped when value_src is NULL), the HDR error of the band's halves against dec (skipped when tones is NULL) and the
// guard floors of dec for qmask and mip_peak. dec: 48 halves per block, texel-major RGB, at most 0x7BFF; value_src: 48
// scaled stored values per block; qmask: one per block; with tones, every source half is at most 0x7BFF. status and
// repacked are 0.
export void ProbeMetricBC6H_ispc(uniform rgba_surface src[], uniform const uint16 dec[],
    uniform const float value_src[], uniform const double tones[], uniform const uint16 qmask[],
    uniform float mip_peak, uniform int64 fp_barrier, uniform bc6h_refine_probe out[])
{
    foreach (xx = 0 ... src->width / 4)
    {
        uint32 s[48];
        uint32 d[48];
        bc6r_load(s, src, xx);
        for (uniform int i = 0; i < 48; i++) d[i] = dec[xx * 48 + i];

        uint64 value[2];
        value[0] = 0;
        value[1] = 0;
        if (value_src != NULL)
        {
            for (uniform int t = 0; t < 16; t++)
            {
                float sv[3];
                for (uniform int c = 0; c < 3; c++) sv[c] = value_src[xx * 48 + 3 * t + c];
                bc6r_value_texel(value, sv, &d[3 * t], fp_barrier);
            }
        }

        // rrefine's fold: ((0 + e0) + e1) + ... + e15.
        double hdr = 0;
        if (tones != NULL)
        {
            for (uniform int t = 0; t < 16; t++) hdr = hdr + bc6r_hdr_texel(tones, &s[3 * t], &d[3 * t], fp_barrier);
        }

        float floors[16];
        float max_floor = bc6r_floors(floors, s, d, qmask[xx], mip_peak, fp_barrier);

        out[xx].value_err[0] = value[0];
        out[xx].value_err[1] = value[1];
        out[xx].hdr_err = hdr;
        for (uniform int t = 0; t < 16; t++) out[xx].floor[t] = floors[t];
        out[xx].max_floor = max_floor;
        out[xx].status = 0;
        for (uniform int i = 0; i < 16; i++) out[xx].repacked[i] = 0;
    }
}

// rrefine's block model (block.rs), integer only: modes 0..13 are D3D modes 1..14.
static uniform const int bc6r_regions[14] = { 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1 };
// Endpoint precision in bits.
static uniform const int bc6r_epb[14] = { 10, 7, 11, 11, 11, 9, 8, 8, 8, 6, 10, 11, 12, 16 };
// Stored bits of a non-base endpoint, R, G, B per mode (the precision itself on the untransformed modes 9 and 10).
static uniform const int bc6r_delta[14 * 3] = {
    5, 5, 5, 6, 6, 6, 5, 4, 4, 4, 5, 4, 4, 4, 5, 5, 5, 5, 6, 5, 5,
    5, 6, 5, 5, 5, 6, 6, 6, 6, 10, 10, 10, 9, 9, 9, 8, 8, 8, 4, 4, 4,
};
// Whether the non-base endpoints are stored as deltas from region 0's A.
static uniform const int bc6r_transformed[14] = { 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 1, 1, 1 };
// Encoded mode fields: two bits for modes 0 and 1, five for the rest.
static uniform const int bc6r_mode_field[14] = { 0, 1, 2, 6, 10, 14, 18, 22, 26, 30, 3, 7, 11, 15 };
// Two bits per texel: region = (pattern >> 2t) & 3.
static uniform const uint32 bc6r_patterns[32] = {
    0x50505050, 0x40404040, 0x54545454, 0x54505040, 0x50404000, 0x55545450, 0x55545040, 0x54504000,
    0x50400000, 0x55555450, 0x55544000, 0x54400000, 0x55555440, 0x55550000, 0x55555500, 0x55000000,
    0x55150100, 0x00004054, 0x15010000, 0x00405054, 0x00004050, 0x15050100, 0x05010000, 0x40505054,
    0x00404050, 0x05010100, 0x14141414, 0x05141450, 0x01155440, 0x00555500, 0x15014054, 0x05414150,
};
// The partition's second anchor texel.
static uniform const int bc6r_anchor2[32] = {
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15,
    15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2,
};
static uniform const int bc6r_w3[8] = { 0, 9, 18, 27, 37, 46, 55, 64 };
static uniform const int bc6r_w4[16] = { 0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64 };

// The endpoint bits of each mode in stream order after the mode field (block.rs L1..L14, generated from it), padded to
// BC6R_SEGS with empty segments (n = 0) so every lane runs the same loop. A segment is endpoint e (0 region 0 A, 1 region
// 0 B, 2 region 1 A, 3 region 1 B) | channel c << 2 | field bit lo << 4 | bit count n << 8 | reversed << 12 (the stream
// holds the field's bits lo .. lo + n high bit first: bcdec's read_bits_r).
#define BC6R_SEGS 23
static uniform const uint16 bc6r_layout[14 * BC6R_SEGS] = {
    0x0146, 0x014A, 0x014B, 0x0A00, 0x0A04, 0x0A08, 0x0501, 0x0147, 0x0406, 0x0505, 0x010B, 0x0407, 0x0509, 0x011B, 0x040A, 0x0502, 0x012B, 0x0503, 0x013B, 0x0000, 0x0000, 0x0000, 0x0000, // L1
    0x0156, 0x0147, 0x0157, 0x0700, 0x010B, 0x011B, 0x014A, 0x0704, 0x015A, 0x012B, 0x0146, 0x0708, 0x013B, 0x015B, 0x014B, 0x0601, 0x0406, 0x0605, 0x0407, 0x0609, 0x040A, 0x0602, 0x0603, // L2
    0x0A00, 0x0A04, 0x0A08, 0x0501, 0x01A0, 0x0406, 0x0405, 0x01A4, 0x010B, 0x0407, 0x0409, 0x01A8, 0x011B, 0x040A, 0x0502, 0x012B, 0x0503, 0x013B, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, // L3
    0x0A00, 0x0A04, 0x0A08, 0x0401, 0x01A0, 0x0147, 0x0406, 0x0505, 0x01A4, 0x0407, 0x0409, 0x01A8, 0x011B, 0x040A, 0x0402, 0x010B, 0x012B, 0x0403, 0x0146, 0x013B, 0x0000, 0x0000, 0x0000, // L4
    0x0A00, 0x0A04, 0x0A08, 0x0401, 0x01A0, 0x014A, 0x0406, 0x0405, 0x01A4, 0x010B, 0x0407, 0x0509, 0x01A8, 0x040A, 0x0402, 0x011B, 0x012B, 0x0403, 0x014B, 0x013B, 0x0000, 0x0000, 0x0000, // L5
    0x0900, 0x014A, 0x0904, 0x0146, 0x0908, 0x014B, 0x0501, 0x0147, 0x0406, 0x0505, 0x010B, 0x0407, 0x0509, 0x011B, 0x040A, 0x0502, 0x012B, 0x0503, 0x013B, 0x0000, 0x0000, 0x0000, 0x0000, // L6
    0x0800, 0x0147, 0x014A, 0x0804, 0x012B, 0x0146, 0x0808, 0x013B, 0x014B, 0x0601, 0x0406, 0x0505, 0x010B, 0x0407, 0x0509, 0x011B, 0x040A, 0x0602, 0x0603, 0x0000, 0x0000, 0x0000, 0x0000, // L7
    0x0800, 0x010B, 0x014A, 0x0804, 0x0156, 0x0146, 0x0808, 0x0157, 0x014B, 0x0501, 0x0147, 0x0406, 0x0605, 0x0407, 0x0509, 0x011B, 0x040A, 0x0502, 0x012B, 0x0503, 0x013B, 0x0000, 0x0000, // L8
    0x0800, 0x011B, 0x014A, 0x0804, 0x015A, 0x0146, 0x0808, 0x015B, 0x014B, 0x0501, 0x0147, 0x0406, 0x0505, 0x010B, 0x0407, 0x0609, 0x040A, 0x0502, 0x012B, 0x0503, 0x013B, 0x0000, 0x0000, // L9
    0x0600, 0x0147, 0x010B, 0x011B, 0x014A, 0x0604, 0x0156, 0x015A, 0x012B, 0x0146, 0x0608, 0x0157, 0x013B, 0x015B, 0x014B, 0x0601, 0x0406, 0x0605, 0x0407, 0x0609, 0x040A, 0x0602, 0x0603, // L10
    0x0A00, 0x0A04, 0x0A08, 0x0A01, 0x0A05, 0x0A09, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, // L11
    0x0A00, 0x0A04, 0x0A08, 0x0901, 0x01A0, 0x0905, 0x01A4, 0x0909, 0x01A8, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, // L12
    0x0A00, 0x0A04, 0x0A08, 0x0801, 0x12A0, 0x0805, 0x12A4, 0x0809, 0x12A8, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, // L13
    0x0A00, 0x0A04, 0x0A08, 0x0401, 0x16A0, 0x0405, 0x16A4, 0x0409, 0x16A8, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, // L14
};

// One parsed block (block.rs Model): ep[region][A|B][channel] codes at the mode's precision, after the delta transform
// is undone; idx[texel] the palette index. A one-region model has part 0 and region 1 all zero.
struct bc6r_model
{
    int mode;
    int part;
    int ep[2][2][3];
    int idx[16];
};

// Bits pos .. pos + n of a block held as two little-endian words; n <= 16, pos + n <= 128. Every shift count stays
// below 64 on every lane (a count of 64 is undefined).
inline uint32 bc6r_get(const uint64 v[2], uint32 pos, uint32 n)
{
    uint32 s = pos & 63;
    uint64 low = (v[0] >> s) | (s == 0 ? (uint64)0 : v[1] << ((64 - s) & 63));
    uint64 x = pos >= 64 ? v[1] >> s : low;
    return (uint32)x & ((1u << n) - 1);
}

// ORs the low n bits of f into bits pos .. pos + n; n <= 16, pos + n <= 128. Shift counts as in bc6r_get.
inline void bc6r_put(uint64 v[2], uint32 pos, uint32 n, uint32 f)
{
    uint32 s = pos & 63;
    uint64 x = (uint64)(f & ((1u << n) - 1));
    uint64 carry = s == 0 ? (uint64)0 : x >> ((64 - s) & 63);
    v[0] |= pos >= 64 ? (uint64)0 : x << s;
    v[1] |= pos >= 64 ? x << s : carry;
}

// The low n bits of x in reverse order; n <= 15.
inline uint32 bc6r_reverse(uint32 x, uint32 n)
{
    uint32 r = 0;
    for (uniform uint32 j = 0; j < 15; j++)
        r |= j < n ? ((x >> j) & 1) << ((n - 1 - j) & 31) : 0;
    return r;
}

// The second anchor texel (block.rs anchors[1]); 0 for one-region modes, whose only anchor is texel 0.
inline int bc6r_anchors(const varying bc6r_model* uniform m)
{
    return bc6r_regions[m->mode] == 2 ? bc6r_anchor2[m->part & 31] : 0;
}

// The region of texel t (block.rs region_of): 0 for one-region modes.
inline int bc6r_region_of(const varying bc6r_model* uniform m, int t)
{
    return bc6r_regions[m->mode] == 2 ? (int)((bc6r_patterns[m->part & 31] >> (2 * t)) & 3) : 0;
}

// rrefine's unpack (block.rs unpack): false for the four reserved mode fields, whose lanes parse as mode 0 and leave a
// model that must not be used.
inline bool bc6r_unpack(varying bc6r_model* uniform m, const uint64 v[2])
{
    int low = (int)(v[0] & 31);
    int mode = low & 3;
    uint32 pos = 2;
    bool ok = true;
    if (mode >= 2)
    {
        ok = false;
        mode = 0;
        pos = 5;
        for (uniform int k = 2; k < 14; k++)
        {
            if (low == bc6r_mode_field[k])
            {
                mode = k;
                ok = true;
            }
        }
    }
    // raw[e][c]: the stored field of endpoint e, channel c
    int raw[4][3];
    for (uniform int e = 0; e < 4; e++)
        for (uniform int c = 0; c < 3; c++) raw[e][c] = 0;
    for (uniform int k = 0; k < BC6R_SEGS; k++)
    {
        uint32 g = bc6r_layout[mode * BC6R_SEGS + k];
        uint32 n = (g >> 8) & 15;
        uint32 x = bc6r_get(v, pos, n);
        if ((g >> 12) != 0) x = bc6r_reverse(x, n);
        raw[g & 3][(g >> 2) & 3] |= (int)(x << ((g >> 4) & 15));
        pos += n;
    }
    bool two = bc6r_regions[mode] == 2;
    int mask = (1 << bc6r_epb[mode]) - 1;
    bool transformed = bc6r_transformed[mode] != 0;
    for (uniform int e = 0; e < 4; e++)
        for (uniform int c = 0; c < 3; c++)
        {
            int code = raw[e][c];
            if (e > 0 && transformed)
            {
                // sign-extend the d-bit delta, add region 0's A, wrap (bcdec's transform_inverse)
                uint32 up = 32 - bc6r_delta[mode * 3 + c];
                code = (((int)((uint32)code << up) >> up) + raw[0][c]) & mask;
            }
            m->ep[e >> 1][e & 1][c] = (e < 2 || two) ? code : 0;
        }
    m->mode = mode;
    m->part = two ? (int)bc6r_get(v, 77, 5) : 0;
    pos = two ? 82 : 65;
    int a1 = bc6r_anchors(m);
    uint32 ib = two ? 3 : 4;
    for (uniform int t = 0; t < 16; t++)
    {
        uint32 w = (t == 0 || (two && t == a1)) ? ib - 1 : ib;
        m->idx[t] = (int)bc6r_get(v, pos, w);
        pos += w;
    }
    return ok;
}

// block.rs delta_fits: on a transformed mode every non-base endpoint lies within its delta's signed range of region 0's
// A, modulo 2^epb. m->mode is in 0..13.
inline bool bc6r_delta_fits(const varying bc6r_model* uniform m)
{
    int mode = m->mode;
    int regions = bc6r_regions[mode];
    int size = 1 << bc6r_epb[mode];
    bool fits = true;
    for (uniform int e = 1; e < 4; e++)
        for (uniform int c = 0; c < 3; c++)
        {
            int r = (m->ep[e >> 1][e & 1][c] - m->ep[0][0][c]) & (size - 1);
            int half = 1 << (bc6r_delta[mode * 3 + c] - 1);
            if (e < 2 * regions && r >= half && r < size - half) fits = false;
        }
    return bc6r_transformed[mode] == 0 || fits;
}

// rrefine's pack (block.rs pack) into v: false where Rust returns an error (a field out of range, a delta that does not
// fit, an anchor index with its top bit set), and v is then unspecified. m->mode is in 0..13.
inline bool bc6r_pack(uint64 v[2], const varying bc6r_model* uniform m)
{
    int mode = m->mode;
    bool two = bc6r_regions[mode] == 2;
    int mask = (1 << bc6r_epb[mode]) - 1;
    int ib = two ? 3 : 4;
    bool ok = m->part >= 0 && m->part < 32 && (two || m->part == 0);
    for (uniform int e = 0; e < 4; e++)
        for (uniform int c = 0; c < 3; c++)
        {
            int code = m->ep[e >> 1][e & 1][c];
            if (code < 0 || code > mask || (e >= 2 && !two && code != 0)) ok = false;
        }
    for (uniform int t = 0; t < 16; t++)
        if (m->idx[t] < 0 || m->idx[t] >= (1 << ib)) ok = false;
    if (!bc6r_delta_fits(m)) ok = false;
    int a1 = bc6r_anchors(m);
    int top = 1 << (ib - 1);
    if (m->idx[0] >= top || (two && m->idx[a1] >= top)) ok = false;

    bool transformed = bc6r_transformed[mode] != 0;
    int raw[4][3];
    for (uniform int e = 0; e < 4; e++)
        for (uniform int c = 0; c < 3; c++)
        {
            int code = m->ep[e >> 1][e & 1][c];
            raw[e][c] = (e > 0 && transformed) ? (code - m->ep[0][0][c]) & ((1 << bc6r_delta[mode * 3 + c]) - 1) : code;
        }
    v[0] = (uint64)bc6r_mode_field[mode];
    v[1] = 0;
    uint32 pos = mode < 2 ? 2 : 5;
    for (uniform int k = 0; k < BC6R_SEGS; k++)
    {
        uint32 g = bc6r_layout[mode * BC6R_SEGS + k];
        uint32 n = (g >> 8) & 15;
        uint32 x = ((uint32)raw[g & 3][(g >> 2) & 3] >> ((g >> 4) & 15)) & ((1u << n) - 1);
        if ((g >> 12) != 0) x = bc6r_reverse(x, n);
        bc6r_put(v, pos, n, x);
        pos += n;
    }
    bc6r_put(v, 77, two ? 5 : 0, (uint32)m->part);
    pos = two ? 82 : 65;
    for (uniform int t = 0; t < 16; t++)
    {
        uint32 w = (t == 0 || (two && t == a1)) ? ib - 1 : ib;
        bc6r_put(v, pos, w, (uint32)m->idx[t]);
        pos += w;
    }
    return ok;
}

// block.rs normalise_anchors into out: swaps a region's A and B and inverts its indices where its anchor's index has
// the top bit set (the decode is unchanged); false where Rust gives None (an index out of range, or a result that fails
// delta_fits: swapping region 0 moves the base of every delta), and out is then unspecified.
inline bool bc6r_normalise_anchors(varying bc6r_model* uniform out, const varying bc6r_model* uniform m)
{
    bool two = bc6r_regions[m->mode] == 2;
    int top = two ? 7 : 15;
    bool ok = true;
    for (uniform int t = 0; t < 16; t++)
        if (m->idx[t] < 0 || m->idx[t] > top) ok = false;
    *out = *m;
    int a1 = bc6r_anchors(m);
    for (uniform int r = 0; r < 2; r++)
    {
        int anchor = r == 0 ? 0 : a1;
        if ((r == 0 || two) && out->idx[anchor] > (top >> 1))
        {
            for (uniform int c = 0; c < 3; c++)
            {
                int a = out->ep[r][0][c];
                out->ep[r][0][c] = out->ep[r][1][c];
                out->ep[r][1][c] = a;
            }
            for (uniform int t = 0; t < 16; t++)
                if (bc6r_region_of(m, t) == r) out->idx[t] = top - out->idx[t];
        }
    }
    return ok && bc6r_delta_fits(out);
}

// bcdec's UF16 unquantize of an endpoint code.
inline int bc6r_unquantise(int code, int epb)
{
    // unsigned: code << 16 leaves int's range at epb 16, where the result is the code itself
    int q = (int)((((uint32)code << 16) + 0x8000) >> epb);
    if (code == 0) q = 0;
    if (code == (1 << epb) - 1) q = 0xFFFF;
    if (epb >= 15) q = code;
    return q;
}

// Region r's palette as the decoder computes it (block.rs palette): halves R, G, B per entry, entries 0..8 (two
// regions) or 0..16 (one region), the rest 0.
inline void bc6r_palette(uint32 pal[48], const varying bc6r_model* uniform m, uniform int r)
{
    int epb = bc6r_epb[m->mode];
    bool two = bc6r_regions[m->mode] == 2;
    int a[3];
    int b[3];
    for (uniform int c = 0; c < 3; c++)
    {
        a[c] = bc6r_unquantise(m->ep[r][0][c], epb);
        b[c] = bc6r_unquantise(m->ep[r][1][c], epb);
    }
    for (uniform int i = 0; i < 16; i++)
    {
        int w = two ? bc6r_w3[i & 7] : bc6r_w4[i];
        for (uniform int c = 0; c < 3; c++)
        {
            // UF16 finish_unquantize of the interpolated value: (v * 31) >> 6
            int v = ((64 - w) * a[c] + w * b[c] + 32) >> 6;
            pal[3 * i + c] = (two && i >= 8) ? 0 : (uint32)((v * 31) >> 6);
        }
    }
}

// The block's decode (block.rs decode): halves, texel-major RGB, each at most 0x7BFF.
inline void bc6r_decode(uint32 dec[48], const varying bc6r_model* uniform m)
{
    uint32 p0[48];
    uint32 p1[48];
    bc6r_palette(p0, m, 0);
    bc6r_palette(p1, m, 1);
    for (uniform int t = 0; t < 16; t++)
    {
        int i = m->idx[t];
        bool second = bc6r_region_of(m, t) != 0;
        for (uniform int c = 0; c < 3; c++) dec[3 * t + c] = second ? p1[3 * i + c] : p0[3 * i + c];
    }
}

// d of the joint moves, in rrefine's order (search.rs DELTAS).
static uniform const int bc6r_deltas[4] = { -1, 1, -2, 2 };

// One joint move (search.rs Search::joint): sign[q] adds sign[q] * d to endpoint q = 2 * region + (0 A, 1 B) on each
// channel in the channel mask; rmask is the regions it re-indexes, regions the regions a block needs for it.
struct bc6r_move
{
    int sign[4];
    int channels;
    int d;
    int rmask;
    int regions;
};

// The joint moves in rrefine's order, k in 0 .. BC6R_JOINT_MOVES: 0..23 (a) both endpoints of region k / 12 on channel
// k / 4 % 3; 24..39 (b) endpoint (k - 24) / 4 % 2 of region (k - 24) / 8 on R, G and B; 40..63 (c) A by d and B by -d,
// as (a); 64..75 (d) all four endpoints on channel (k - 64) / 4, two-region blocks only. d is bc6r_deltas[k % 4]. Per
// sweep a two-region block tries 76 candidates (24 + 16 + 24 + 12) and a one-region block 32 (12 + 8 + 12; hand values).
#define BC6R_JOINT_MOVES 76
inline uniform bc6r_move bc6r_joint_move(uniform int k)
{
    uniform bc6r_move mv;
    uniform int family = k < 24 ? 0 : (k < 40 ? 1 : (k < 64 ? 2 : 3));
    uniform int j = k - (family == 0 ? 0 : (family == 1 ? 24 : (family == 2 ? 40 : 64)));
    mv.d = bc6r_deltas[j & 3];
    for (uniform int q = 0; q < 4; q++) mv.sign[q] = 0;
    if (family == 1)
    {
        uniform int r = j / 8;
        mv.sign[2 * r + ((j / 4) & 1)] = 1;
        mv.channels = 7;
        mv.rmask = 1 << r;
        mv.regions = r + 1;
    }
    else if (family == 3)
    {
        for (uniform int q = 0; q < 4; q++) mv.sign[q] = 1;
        mv.channels = 1 << (j / 4);
        mv.rmask = 3;
        mv.regions = 2;
    }
    else
    {
        uniform int r = j / 12;
        mv.sign[2 * r] = 1;
        mv.sign[2 * r + 1] = family == 0 ? 1 : -1;
        mv.channels = 1 << ((j / 4) % 3);
        mv.rmask = 1 << r;
        mv.regions = r + 1;
    }
    return mv;
}

// rrefine's moved / moved_rgb (search.rs) into cand: cur with the move applied. False when a code leaves
// 0 .. 2^epb - 1: the move is refused, never clamped, which also keeps every decode half at most 0x7BFF (the tone
// table's last row).
inline bool bc6r_moved(varying bc6r_model* uniform cand, const varying bc6r_model* uniform cur,
    const uniform bc6r_move* uniform mv)
{
    *cand = *cur;
    int top = (1 << bc6r_epb[cur->mode]) - 1;
    bool ok = true;
    for (uniform int q = 0; q < 4; q++)
        for (uniform int c = 0; c < 3; c++)
            if (mv->sign[q] != 0 && ((mv->channels >> c) & 1) != 0)
            {
                int v = cand->ep[q >> 1][q & 1][c] + mv->sign[q] * mv->d;
                if (v < 0 || v > top) ok = false;
                cand->ep[q >> 1][q & 1][c] = v;
            }
    return ok;
}

// a < b for u128s held as (low, high).
inline bool bc6r_less(const uint64 a[2], const uint64 b[2])
{
    return a[1] < b[1] || (a[1] == b[1] && a[0] < b[0]);
}

// rrefine's fold of 16 texel errors (u128, exact, so the order cannot change it).
inline void bc6r_fold(uint64 err[2], const uint64 elo[16], const uint64 ehi[16])
{
    err[0] = 0;
    err[1] = 0;
    for (uniform int t = 0; t < 16; t++)
    {
        uint64 low = err[0] + elo[t];
        err[1] = err[1] + ehi[t] + (low < err[0] ? (uint64)1 : (uint64)0);
        err[0] = low;
    }
}

// The Grid value errors of m's decode against sv (48 scaled stored values), per texel as (elo, ehi).
inline void bc6r_value_errors(uint64 elo[16], uint64 ehi[16], const varying bc6r_model* uniform m, const float sv[48],
    uniform int64 fp_barrier)
{
    uint32 d[48];
    bc6r_decode(d, m);
    for (uniform int t = 0; t < 16; t++)
    {
        uint64 acc[2];
        acc[0] = 0;
        acc[1] = 0;
        bc6r_value_texel(acc, &sv[3 * t], &d[3 * t], fp_barrier);
        elo[t] = acc[0];
        ehi[t] = acc[1];
    }
}

// D11's double error of one palette entry e for the scaled source s (metric.rs double_sum): the f32 differences
// widened to f64, squared, summed (R + G) + B. On the Grid a difference has at most 24 significant bits, so each square
// is exact; the barriers on the squares and on the partial sum keep fast-math from fusing or reassociating it, so the
// sum is bit-identical to Rust's on every target.
inline double bc6r_double_sum(const float s[], const float e[], uniform int64 fp_barrier)
{
    double q[3];
    for (uniform int c = 0; c < 3; c++)
    {
        double diff = (double)(s[c] - e[c]);
        q[c] = bc6r_bar(diff * diff, fp_barrier);
    }
    return bc6r_bar(q[0] + q[1], fp_barrier) + q[2];
}

// D11's pre-select (metric.rs InRange::select) for the scaled source s over palette entries 0 .. lim of d0, or of d1
// on r1 lanes (each scaled as bc6r_value_texel scales a decode). w, the first entry with the least double sum, is
// scored exactly. An entry whose sum lies at most 8 doubles above w's is a candidate, unless it comes after w and
// decodes as w (its exact error equals w's, so it never wins); with a candidate the pick is the exact first of the
// least over w and the candidates in index order. The double sums are within two roundings of the exact errors, so
// the pick is the exhaustive one. Returns the entry and its exact error in err (low, high). Cost: lim double sums and
// one exact score per call; the slow path (any candidate) adds one exact score per candidate and w's again.
inline int bc6r_preselect(uint64 err[2], const float s[], const float d0[], const float d1[], bool r1, int lim,
    uniform int64 fp_barrier)
{
    double dk[16];
    int w = 0;
    double dw = 0;
    for (uniform int k = 0; k < 16; k++)
    {
        if (k < lim)
        {
            float e[3];
            for (uniform int c = 0; c < 3; c++) e[c] = r1 ? d1[3 * k + c] : d0[3 * k + c];
            dk[k] = bc6r_double_sum(s, e, fp_barrier);
            if (k == 0 || dk[k] < dw)
            {
                w = k;
                dw = dk[k];
            }
        }
    }
    float wd[3];
    for (uniform int c = 0; c < 3; c++) wd[c] = r1 ? d1[3 * w + c] : d0[3 * w + c];
    // Non-negative doubles order as their bits.
    uint64 limit = intbits(dw) + 8;
    uint32 cand = 0;
    for (uniform int k = 0; k < 16; k++)
    {
        if (k < lim && k != w && intbits(dk[k]) <= limit)
        {
            bool twin = k > w;
            for (uniform int c = 0; c < 3; c++)
                twin = twin && intbits(r1 ? d1[3 * k + c] : d0[3 * k + c]) == intbits(wd[c]);
            if (!twin) cand |= (uint32)1 << k;
        }
    }
    err[0] = 0;
    err[1] = 0;
    for (uniform int c = 0; c < 3; c++) bc6r_add_square(err, bc6r_units(s[c] - wd[c]));
    int best = w;
    if (cand != 0)
    {
        cand |= (uint32)1 << w;
        bool first = true;
        for (uniform int k = 0; k < 16; k++)
        {
            if (((cand >> k) & 1) != 0)
            {
                uint64 acc[2];
                acc[0] = 0;
                acc[1] = 0;
                for (uniform int c = 0; c < 3; c++)
                    bc6r_add_square(acc, bc6r_units(s[c] - (r1 ? d1[3 * k + c] : d0[3 * k + c])));
                if (first || bc6r_less(acc, err))
                {
                    best = k;
                    err[0] = acc[0];
                    err[1] = acc[1];
                    first = false;
                }
            }
        }
    }
    return best;
}

// rrefine's reindex_regions (search.rs) on the Grid value metric: each texel of a region in rmask takes its best palette
// entry by the true error, the first of equal errors (bc6r_preselect), and its error in (elo, ehi); then
// normalise_anchors. Region 0's anchor (texel 0) takes the upper half only through the swap; when that swap breaks a
// delta, texel 0 is selected again over the lower half alone. False when no anchor form is valid; m is then
// unspecified. Cost: one palette per region in rmask, then one pre-select per re-indexed texel over 16 (one region) or
// 8 (two) entries, and a second one of texel 0 over the lower half when the first normalise fails.
inline bool bc6r_reindex(varying bc6r_model* uniform m, uint64 elo[16], uint64 ehi[16], const float sv[48],
    uniform int rmask, uniform int64 fp_barrier)
{
    bool two = bc6r_regions[m->mode] == 2;
    int n = two ? 8 : 16;
    int half = n >> 1;
    // Each entry scaled as bc6r_value_texel scales a decode; region 1's only on two-region lanes.
    float dp[2][48];
    for (uniform int r = 0; r < 2; r++)
    {
        if (((rmask >> r) & 1) != 0 && (r == 0 || two))
        {
            uint32 pal[48];
            bc6r_palette(pal, m, r);
            for (uniform int i = 0; i < 48; i++) dp[r][i] = bc6r_barf(bc6r_h2f(pal[i]) * 255.0f, fp_barrier);
        }
    }
    for (uniform int t = 0; t < 16; t++)
    {
        int r = bc6r_region_of(m, t);
        if (((rmask >> r) & 1) != 0)
        {
            uint64 acc[2];
            m->idx[t] = bc6r_preselect(acc, &sv[3 * t], dp[0], dp[1], r != 0, n, fp_barrier);
            elo[t] = acc[0];
            ehi[t] = acc[1];
        }
    }
    // Normalised into nm: bc6r_normalise_anchors leaves its output unspecified on failure, and the fallback starts from
    // the re-indexed m.
    bc6r_model nm;
    bool ok = bc6r_normalise_anchors(&nm, m);
    if (!ok && (rmask & 1) != 0 && m->idx[0] >= half)
    {
        // Texel 0 is in region 0; the lower half gets its own winner and candidates.
        uint64 acc[2];
        m->idx[0] = bc6r_preselect(acc, &sv[0], dp[0], dp[1], false, half, fp_barrier);
        elo[0] = acc[0];
        ehi[0] = acc[1];
        ok = bc6r_normalise_anchors(&nm, m);
    }
    if (ok) *m = nm;
    return ok;
}

// rrefine's try_move (search.rs) on the value route, on lanes where live: the candidate must pass the delta pre-filter
// (as it is or, for a move that re-indexes region 0, with region 0's endpoints swapped), re-index, lower the block error
// strictly and pack; it then becomes the current model with its texel errors, error and bytes. Returns whether it did.
inline bool bc6r_try_move(varying bc6r_model* uniform cur, uint64 elo[16], uint64 ehi[16], uint64 err[2],
    uint64 bytes[2], varying bc6r_model* uniform cand, bool live, uniform int rmask, const float sv[48],
    uniform int64 fp_barrier)
{
    bool ok = live;
    if (ok)
    {
        bc6r_model swapped = *cand;
        for (uniform int c = 0; c < 3; c++)
        {
            swapped.ep[0][0][c] = cand->ep[0][1][c];
            swapped.ep[0][1][c] = cand->ep[0][0][c];
        }
        ok = bc6r_delta_fits(cand) || ((rmask & 1) != 0 && bc6r_delta_fits(&swapped));
    }
    uint64 nlo[16];
    uint64 nhi[16];
    if (ok)
    {
        for (uniform int t = 0; t < 16; t++)
        {
            nlo[t] = elo[t];
            nhi[t] = ehi[t];
        }
        ok = bc6r_reindex(cand, nlo, nhi, sv, rmask, fp_barrier);
    }
    uint64 nerr[2];
    if (ok)
    {
        bc6r_fold(nerr, nlo, nhi);
        ok = bc6r_less(nerr, err);
    }
    uint64 packed[2];
    if (ok) ok = bc6r_pack(packed, cand);
    if (ok)
    {
        *cur = *cand;
        for (uniform int t = 0; t < 16; t++)
        {
            elo[t] = nlo[t];
            ehi[t] = nhi[t];
        }
        err[0] = nerr[0];
        err[1] = nerr[1];
        bytes[0] = packed[0];
        bytes[1] = packed[1];
    }
    return ok;
}

// a += b for u128s held as (low, high).
inline void bc6r_add128(uint64 a[2], const uint64 b[2])
{
    uint64 low = a[0] + b[0];
    a[1] = a[1] + b[1] + (low < a[0] ? (uint64)1 : (uint64)0);
    a[0] = low;
}

// The re-pick (plan Part 2, D8): rrefine's repick.rs, the combo trial's cheap re-pick at its measured knobs (8
// partitions, the 8 seeds of least error polished by up to 3 sweeps, one-orientation pruning and guard-aware re-index
// off). It runs before the sweeps, once per re-picked block.

// The ranking's mode: D3D mode 10 (model mode 9), two regions, untransformed.
#define BC6R_RANK_MODE 9
// Partitions kept from the ranking (repick.rs REPICK_PARTS).
#define BC6R_PARTS 8
// Seed slots: 10 x a kept partition's rank + its two-region mode, then BC6R_TWO_SEEDS + the one-region mode - 10
// (84, hand value).
#define BC6R_TWO_SEEDS (10 * BC6R_PARTS)
#define BC6R_SEEDS (BC6R_TWO_SEEDS + 4)
// Seeds prepared: the two-region seeds and 4 diagonals of each one-region mode (96, hand value).
#define BC6R_SEED_TRIES (BC6R_TWO_SEEDS + 16)
// Seeds polished (REPICK_PTOP) and their sweeps (REPICK_POLISH).
#define BC6R_PTOP 8
#define BC6R_POLISH 3
// Polish moves of a two-region seed (bc6r_polish_move); a one-region seed takes the first 12.
#define BC6R_POLISH_MOVES 24
// The mode of a seed slot whose seed did not prepare.
#define BC6R_NO_SEED 255

// An endpoint code's decoded half (block.rs finished): bcdec's unquantise, then UF16 finish ((v * 31) >> 6).
inline uint32 bc6r_finished(int code, uniform int epb)
{
    return (uint32)((bc6r_unquantise(code, epb) * 31) >> 6);
}

// The first code in 0 .. hi whose finished half is at least h (repick.rs seed_code's lower_bound; finished is
// non-decreasing in the code): a binary search of at most 16 steps (hi < 2^16), run as 17 masked steps so every lane
// takes the same loop.
inline int bc6r_lower_bound(uint32 h, uniform int epb, int hi)
{
    int lo = 0;
    for (uniform int i = 0; i < 17; i++)
    {
        int mid = lo + ((hi - lo) >> 1);
        bool below = bc6r_finished(mid, epb) < h;
        if (lo < hi)
        {
            if (below)
                lo = mid + 1;
            else
                hi = mid;
        }
    }
    return lo;
}

// repick.rs seed_code: the lowest endpoint code nearest to the finite unsigned half h at precision epb (at 16 bits
// several codes finish to the same half).
inline int bc6r_seed_code(uint32 h, uniform int epb)
{
    int upper = bc6r_lower_bound(h, epb, (1 << epb) - 1);
    int code = upper;
    if (upper > 0)
    {
        uint32 lower = bc6r_finished(upper - 1, epb);
        uint32 at = bc6r_finished(upper, epb);
        uint32 below = lower > h ? lower - h : h - lower;
        uint32 above = at > h ? at - h : h - at;
        if (below <= above)
        {
            if (epb == 16)
                code = bc6r_lower_bound(lower, epb, upper - 1);
            else
                code = upper - 1;
        }
    }
    return code;
}

// repick.rs bounds: each region's least (lo) and greatest (hi) source half per channel, region 1 being the texels whose
// two pattern bits are non-zero (pattern 0: one region). s: the source's halves, texel-major RGB.
inline void bc6r_bounds(uint32 lo[2][3], uint32 hi[2][3], const uint32 s[48], uint32 pattern)
{
    for (uniform int r = 0; r < 2; r++)
        for (uniform int c = 0; c < 3; c++)
        {
            lo[r][c] = 0xFFFF;
            hi[r][c] = 0;
        }
    for (uniform int t = 0; t < 16; t++)
    {
        bool second = ((pattern >> (2 * t)) & 3) != 0;
        for (uniform int c = 0; c < 3; c++)
        {
            uint32 v = s[3 * t + c];
            if (second)
            {
                lo[1][c] = min(lo[1][c], v);
                hi[1][c] = max(hi[1][c], v);
            }
            else
            {
                lo[0][c] = min(lo[0][c], v);
                hi[0][c] = max(hi[0][c], v);
            }
        }
    }
}

// repick.rs quantise of one region's bounds at precision epb: q[0] the codes of its least halves, q[1] of its greatest.
inline void bc6r_quantise(int q[2][3], const uint32 lo[3], const uint32 hi[3], uniform int epb)
{
    for (uniform int c = 0; c < 3; c++)
    {
        q[0][c] = bc6r_seed_code(lo[c], epb);
        q[1][c] = bc6r_seed_code(hi[c], epb);
    }
}

// Region r's seed endpoints from quantised bounds q (repick.rs orient): R runs from least to greatest; G and B each
// swap where bit 0 (G) or bit 1 (B) of diagonal is set, the box's four diagonals.
inline void bc6r_orient(varying bc6r_model* uniform m, uniform int r, const int q[2][3], int diagonal)
{
    for (uniform int c = 0; c < 3; c++)
    {
        uniform int bit = c == 0 ? 0 : 1 << (c - 1);
        bool swap = (diagonal & bit) != 0;
        m->ep[r][0][c] = swap ? q[1][c] : q[0][c];
        m->ep[r][1][c] = swap ? q[0][c] : q[1][c];
    }
}

// repick.rs project_seed: where m's deltas do not fit (bc6r_delta_fits), every non-base endpoint code is pulled into its
// delta's window around region 0's A, modulo 2^epb, by the shorter way round on a wrapped window (distance in codes).
inline void bc6r_project_seed(varying bc6r_model* uniform m)
{
    if (!bc6r_delta_fits(m))
    {
        int mode = m->mode;
        int mask = (1 << bc6r_epb[mode]) - 1;
        int regions = bc6r_regions[mode];
        for (uniform int e = 1; e < 4; e++)
        {
            if (e < 2 * regions)
            {
                for (uniform int c = 0; c < 3; c++)
                {
                    int a = m->ep[0][0][c];
                    int half = 1 << (bc6r_delta[mode * 3 + c] - 1);
                    int lo = (a + mask + 1 - half) & mask;
                    int hi = (a + half - 1) & mask;
                    int v = m->ep[e >> 1][e & 1][c];
                    // A wrapped window is [0, hi] plus [lo, mask].
                    if (lo <= hi)
                        v = clamp(v, lo, hi);
                    else if (v > hi && v < lo)
                        v = v - hi <= lo - v ? hi : lo;
                    m->ep[e >> 1][e & 1][c] = v;
                }
            }
        }
    }
}

// A prepared seed, compact (D8): its model's mode (BC6R_NO_SEED for a slot without a seed), partition, 12 endpoint
// codes (region, A|B, channel) and 16 indices at 4 bits each, and its block error: (low, high) on the value route, the
// f64's bits and 0 on the HDR route (a non-negative double orders as its bits). 50 bytes per lane.
struct bc6r_seed
{
    uint8 mode;
    uint8 part;
    uint16 ep[12];
    uint64 idx;
    uint64 err[2];
};

// m into rec with block error err; a slot without a seed where !ok.
inline void bc6r_seed_put(varying bc6r_seed* uniform rec, const varying bc6r_model* uniform m, const uint64 err[2],
    bool ok)
{
    rec->mode = (uint8)(ok ? m->mode : BC6R_NO_SEED);
    rec->part = (uint8)m->part;
    for (uniform int i = 0; i < 12; i++) rec->ep[i] = (uint16)m->ep[i / 6][(i / 3) & 1][i % 3];
    uint64 idx = 0;
    for (uniform int t = 0; t < 16; t++) idx |= ((uint64)(m->idx[t] & 15)) << (4 * t);
    rec->idx = idx;
    rec->err[0] = err[0];
    rec->err[1] = err[1];
}

// The model of a seed slot that holds a seed.
inline void bc6r_seed_get(varying bc6r_model* uniform m, const varying bc6r_seed* uniform rec)
{
    m->mode = rec->mode;
    m->part = rec->part;
    for (uniform int i = 0; i < 12; i++) m->ep[i / 6][(i / 3) & 1][i % 3] = rec->ep[i];
    for (uniform int t = 0; t < 16; t++) m->idx[t] = (int)((rec->idx >> (4 * t)) & 15);
}

// The BC6R_PARTS partitions of least score in rank order (repick.rs sorts by score, then partition): each pick is the
// first partition of least score not taken yet.
inline void bc6r_top_parts(int top[BC6R_PARTS], const uint64 score[32][2])
{
    uint32 taken = 0;
    for (uniform int j = 0; j < BC6R_PARTS; j++)
    {
        int best = 0;
        uint64 least[2];
        least[0] = 0;
        least[1] = 0;
        bool found = false;
        for (uniform int p = 0; p < 32; p++)
        {
            if (((taken >> p) & 1) == 0 && (!found || bc6r_less(score[p], least)))
            {
                best = p;
                least[0] = score[p][0];
                least[1] = score[p][1];
                found = true;
            }
        }
        top[j] = best;
        taken |= (uint32)1 << best;
    }
}

// The seeds to polish (repick.rs repick): the BC6R_PTOP prepared seeds of least error, ties to the earlier slot, which
// is every prepared seed when there are at most that many. chosen[j]: a slot, or -1.
inline void bc6r_polish_set(int chosen[BC6R_PTOP], const bc6r_seed seeds[BC6R_SEEDS])
{
    uint64 taken[2];
    taken[0] = 0;
    taken[1] = 0;
    for (uniform int j = 0; j < BC6R_PTOP; j++)
    {
        int best = -1;
        uint64 least[2];
        least[0] = 0;
        least[1] = 0;
        for (uniform int k = 0; k < BC6R_SEEDS; k++)
        {
            bool open = seeds[k].mode != BC6R_NO_SEED && ((taken[k >> 6] >> (k & 63)) & 1) == 0;
            if (open && (best < 0 || bc6r_less(seeds[k].err, least)))
            {
                best = k;
                least[0] = seeds[k].err[0];
                least[1] = seeds[k].err[1];
            }
        }
        chosen[j] = best;
        if (best >= 64)
            taken[1] |= (uint64)1 << (best - 64);
        else if (best >= 0)
            taken[0] |= (uint64)1 << best;
    }
}

// The polish moves in rrefine's order (search.rs Search::single with deltas -1, 1), k in 0 .. BC6R_POLISH_MOVES:
// endpoint (k / 6) % 2 of region k / 12 on channel (k / 2) % 3 by -1 (k even) or 1, re-indexing that region.
inline uniform bc6r_move bc6r_polish_move(uniform int k)
{
    uniform bc6r_move mv;
    uniform int r = k / 12;
    for (uniform int q = 0; q < 4; q++) mv.sign[q] = 0;
    mv.sign[2 * r + (k / 6) % 2] = 1;
    mv.channels = 1 << ((k / 2) % 3);
    mv.d = (k & 1) != 0 ? 1 : -1;
    mv.rmask = 1 << r;
    mv.regions = r + 1;
    return mv;
}

// repick.rs rank_partitions on the Grid value metric: every partition scored on D3D mode 10 by the sum over its two
// regions of the best diagonal's error (each texel at its least-error entry of the region's 8, bc6r_preselect's exact
// error), the first diagonal of equal errors. score[p]: (low, high); diagonal[p]: region 0's in bits 0-1, region 1's in
// bits 2-3. s: the source's halves (the bounds); sv: its scaled stored values. Cost: 32 partitions x 4 diagonals x 16
// texels x 8 entries, 16,384 texel-entry evaluations (hand value).
inline void bc6r_rank_partitions(uint64 score[32][2], int diagonal[32], const uint32 s[48], const float sv[48],
    uniform int64 fp_barrier)
{
    uniform int epb = bc6r_epb[BC6R_RANK_MODE];
    for (uniform int p = 0; p < 32; p++)
    {
        uniform uint32 pattern = bc6r_patterns[p];
        uint32 lo[2][3];
        uint32 hi[2][3];
        bc6r_bounds(lo, hi, s, pattern);
        bc6r_model m;
        m.mode = BC6R_RANK_MODE;
        m.part = p;
        for (uniform int i = 0; i < 12; i++) m.ep[i / 6][(i / 3) & 1][i % 3] = 0;
        for (uniform int t = 0; t < 16; t++) m.idx[t] = 0;
        score[p][0] = 0;
        score[p][1] = 0;
        diagonal[p] = 0;
        for (uniform int r = 0; r < 2; r++)
        {
            int q[2][3];
            bc6r_quantise(q, lo[r], hi[r], epb);
            uint64 best[2];
            best[0] = 0;
            best[1] = 0;
            for (uniform int d = 0; d < 4; d++)
            {
                bc6r_orient(&m, r, q, d);
                uint32 pal[48];
                bc6r_palette(pal, &m, r);
                float dp[24];
                for (uniform int i = 0; i < 24; i++) dp[i] = bc6r_barf(bc6r_h2f(pal[i]) * 255.0f, fp_barrier);
                uint64 e[2];
                e[0] = 0;
                e[1] = 0;
                for (uniform int t = 0; t < 16; t++)
                {
                    if (((pattern >> (2 * t)) & 3) == r)
                    {
                        uint64 x[2];
                        bc6r_preselect(x, &sv[3 * t], dp, dp, false, 8, fp_barrier);
                        bc6r_add128(e, x);
                    }
                }
                if (d == 0 || bc6r_less(e, best))
                {
                    best[0] = e[0];
                    best[1] = e[1];
                    diagonal[p] = (diagonal[p] & ~(3 << (2 * r))) | (d << (2 * r));
                }
            }
            bc6r_add128(score[p], best);
        }
    }
}

// repick.rs prepare_seed on the Grid value metric: m projected (bc6r_project_seed), re-indexed on every region
// (bc6r_reindex) and packed; its block error in err. False: no seed.
inline bool bc6r_prepare_seed(varying bc6r_model* uniform m, uint64 err[2], const float sv[48],
    uniform int64 fp_barrier)
{
    bc6r_project_seed(m);
    uint64 elo[16];
    uint64 ehi[16];
    for (uniform int t = 0; t < 16; t++)
    {
        elo[t] = 0;
        ehi[t] = 0;
    }
    bool ok = bc6r_reindex(m, elo, ehi, sv, 3, fp_barrier);
    uint64 packed[2];
    if (ok) ok = bc6r_pack(packed, m);
    bc6r_fold(err, elo, ehi);
    return ok;
}

// The first half of rrefine's re-pick (repick.rs Search::repick) on the Grid value metric: ranks the partitions
// (bc6r_rank_partitions), seeds the 8 best on the ten two-region modes with their diagonals and each one-region mode at
// its best diagonal (strictly least error), each prepared (bc6r_prepare_seed), and chooses the seeds to polish
// (bc6r_polish_set). s: the source's halves (the stored values' binary16 halves); sv: its scaled stored values. Per
// block: the ranking's 16,384 texel-entry evaluations and up to 96 seed re-indexes.
inline void bc6r_value_seeds(int chosen[BC6R_PTOP], bc6r_seed seeds[BC6R_SEEDS], const uint32 s[48],
    const float sv[48], uniform int64 fp_barrier)
{
    uint64 score[32][2];
    int diagonal[32];
    bc6r_rank_partitions(score, diagonal, s, sv, fp_barrier);
    int top[BC6R_PARTS];
    bc6r_top_parts(top, score);

    uint32 lo[2][3];
    uint32 hi[2][3];
    int diag = 0;
    // A one-region mode's best diagonal so far.
    bc6r_model best;
    uint64 best_err[2];
    bool have = false;
    for (uniform int i = 0; i < 12; i++) best.ep[i / 6][(i / 3) & 1][i % 3] = 0;
    for (uniform int t = 0; t < 16; t++) best.idx[t] = 0;
    best.mode = 0;
    best.part = 0;
    best_err[0] = 0;
    best_err[1] = 0;
    // One loop, so the seeds share one inlined re-index: the two-region seeds, then 4 diagonals of each one-region mode.
    for (uniform int i = 0; i < BC6R_SEED_TRIES; i++)
    {
        uniform bool two = i < BC6R_TWO_SEEDS;
        uniform int one = i - BC6R_TWO_SEEDS;
        uniform int mode = two ? i % 10 : 10 + one / 4;
        uniform int epb = bc6r_epb[mode];
        if (two && i % 10 == 0)
        {
            int p = top[i / 10];
            bc6r_bounds(lo, hi, s, bc6r_patterns[p]);
            diag = diagonal[p];
        }
        if (i == BC6R_TWO_SEEDS) bc6r_bounds(lo, hi, s, 0);
        bc6r_model m;
        m.mode = mode;
        m.part = two ? top[i / 10] : 0;
        for (uniform int k = 0; k < 12; k++) m.ep[k / 6][(k / 3) & 1][k % 3] = 0;
        for (uniform int t = 0; t < 16; t++) m.idx[t] = 0;
        int q[2][3];
        for (uniform int r = 0; r < (two ? 2 : 1); r++)
        {
            bc6r_quantise(q, lo[r], hi[r], epb);
            bc6r_orient(&m, r, q, two ? (diag >> (2 * r)) & 3 : one & 3);
        }
        uint64 e[2];
        bool ok = bc6r_prepare_seed(&m, e, sv, fp_barrier);
        if (two)
        {
            bc6r_seed_put(&seeds[i], &m, e, ok);
        }
        else
        {
            if ((one & 3) == 0) have = false;
            if (ok && (!have || bc6r_less(e, best_err)))
            {
                best = m;
                best_err[0] = e[0];
                best_err[1] = e[1];
                have = true;
            }
            if ((one & 3) == 3) bc6r_seed_put(&seeds[BC6R_TWO_SEEDS + one / 4], &best, best_err, have);
        }
    }

    bc6r_polish_set(chosen, seeds);
}

// The polish and final-sweep pools (Notes PC1, PC2). A band's chosen seeds are its jobs: bc6r_seed_pass records them
// (peak route: bc6r_hdr_seed_pass), bc6r_value_sweeps polishes them grouped by shape (bc6r_hdr_sweeps), so a gang
// re-indexes one set of texels over one palette size, bc6r_pick_pass takes each block's winner into its state record, and
// the same sweeps run again over the states grouped by the winner's shape. A polished seed depends on its own record, its
// block's source and, on the peak route, its block's floors alone, so the grouping changes no byte.

// The scratch, 80 words a block: BC6R_RECS records a block (63 words), then two job lists of 8 uint32 a block (4 + 4
// words), then 17 floats a block (16 floors and the max floor, 8.5 words) and the final pool's first order, one uint32 a
// block (0.5 words): 63 + 4 + 4 + 8.5 + 0.5 = 80. Record 8 is the reserve on the peak route until the pick, then each
// block's state on both routes. The value route leaves the floors unused.
// A record: mode (BC6R_NO_SEED: none) | partition << 8 | slot << 16, the 12 endpoint codes in 3 words, the 16 indices
// at 4 bits, the block error (low, high). Its rank is its place in bc6r_polish_set's order.
#define BC6R_REC 7
#define BC6R_RECS 9

// One band's arguments of RefineBlocksBC6H_ispc, n its blocks.
struct bc6r_band
{
    uniform rgba_surface* uniform src;
    uniform uint8* uniform blocks;
    uniform const uint8* uniform flags;
    uniform bool peak;
    uniform const float* uniform value_src;
    uniform const double* uniform tones;
    uniform const uint16* uniform qmask;
    uniform float mip_peak;
    uniform int items;
    uniform int64 fp_barrier;
    uniform bc6h_refine_probe* uniform probe;
    uniform int n;
    uniform uint64* uniform recs; // NULL: no pool
    uniform uint32* uniform list1;
    uniform uint32* uniform list2;
    uniform float* uniform floors; // peak route: 16 floors and the max floor a block
    uniform uint32* uniform last;  // the final pool's first order: one block a job
    uniform bool repicks;          // items has 0x10
};

inline int bc6r_rec_at(int block, int rank) { return BC6R_REC * (BC6R_RECS * block + rank); }

// Where a block's 16 floors and max floor start in the band's floors.
#define BC6R_FLOOR_AT(block) (17 * (block))

// The slot bits of a state record (record 8, after the pick): the block's state differs from its base.
#define BC6R_CHANGED 0x100

inline void bc6r_rec_put(uniform uint64 recs[], int at, const varying bc6r_model* uniform m, uint32 slot,
    const uint64 err[2])
{
    recs[at] = (uint64)((uint32)(m->mode | (m->part << 8)) | (slot << 16));
    for (uniform int w = 0; w < 3; w++)
    {
        uint64 x = 0;
        for (uniform int j = 0; j < 4; j++)
        {
            uniform int i = 4 * w + j;
            x |= ((uint64)(uint32)m->ep[i / 6][(i / 3) & 1][i % 3]) << (16 * j);
        }
        recs[at + 1 + w] = x;
    }
    uint64 idx = 0;
    for (uniform int t = 0; t < 16; t++) idx |= ((uint64)(m->idx[t] & 15)) << (4 * t);
    recs[at + 4] = idx;
    recs[at + 5] = err[0];
    recs[at + 6] = err[1];
}

// The model and error of a record that holds a seed; returns its slot.
inline uint32 bc6r_rec_get(varying bc6r_model* uniform m, uint64 err[2], uniform const uint64 recs[], int at)
{
    uint32 head = (uint32)recs[at];
    m->mode = (int)(head & 255);
    m->part = (int)((head >> 8) & 255);
    for (uniform int w = 0; w < 3; w++)
    {
        uint64 x = recs[at + 1 + w];
        for (uniform int j = 0; j < 4; j++)
        {
            uniform int i = 4 * w + j;
            m->ep[i / 6][(i / 3) & 1][i % 3] = (int)((uint32)(x >> (16 * j)) & 0xFFFF);
        }
    }
    uint64 idx = recs[at + 4];
    for (uniform int t = 0; t < 16; t++) m->idx[t] = (int)((uint32)(idx >> (4 * t)) & 15);
    err[0] = recs[at + 5];
    err[1] = recs[at + 6];
    return head >> 16;
}

inline void bc6r_block_bytes(uint64 v[2], uniform const uint8 blocks[], int xx)
{
    v[0] = 0;
    v[1] = 0;
    for (uniform int i = 0; i < 16; i++) v[i >> 3] |= ((uint64)blocks[xx * 16 + i]) << (8 * (i & 7));
}

// Pass 1: the chosen seeds of every block that re-picks, in rank order; a kept block, a reserved mode and a skipped
// block get none. The unchosen seeds are dropped: each one's error is at least every chosen seed's, at a higher slot
// where equal, and the polish only lowers those, so on this route, where no guard refuses a seed, it never wins.
noinline void bc6r_seed_pass(const uniform bc6r_band* uniform b)
{
    foreach (xx = 0 ... b->n)
    {
        for (uniform int j = 0; j < BC6R_PTOP; j++) b->recs[bc6r_rec_at(xx, j)] = BC6R_NO_SEED;
        uint64 base[2];
        bc6r_block_bytes(base, b->blocks, xx);
        bc6r_model m;
        if (bc6r_unpack(&m, base) && (b->flags[xx] & 3) == 0)
        {
            float sv[48];
            for (uniform int i = 0; i < 48; i++) sv[i] = b->value_src[xx * 48 + i];
            uint32 s[48];
            bc6r_load(s, b->src, xx);
            int chosen[BC6R_PTOP];
            bc6r_seed seeds[BC6R_SEEDS];
            bc6r_value_seeds(chosen, seeds, s, sv, b->fp_barrier);
            for (uniform int j = 0; j < BC6R_PTOP; j++)
            {
                int k = chosen[j];
                if (k >= 0)
                {
                    bc6r_seed rec = seeds[k];
                    bc6r_seed_get(&m, &rec);
                    bc6r_rec_put(b->recs, bc6r_rec_at(xx, j), &m, (uint32)k, rec.err);
                }
            }
        }
    }
}

// Jobs into a list by a stable counting sort on region count and partition (33 keys), so a shape's jobs keep block, then
// rank order; returns their count. The jobs are the records at ranks first .. first + ranks of every block (those that
// hold a seed or a state), entered as ranks * block + rank: the polish takes 8 ranks from 0, the final pool the state
// record alone, which is entered as its block. A uniform loop: lanes that share a key must not lose counts. Mode is not
// in the key: modes of one shape differ only in which moves they refuse.
noinline uniform int bc6r_sort(const uniform bc6r_band* uniform b, uniform uint32 list[], uniform int first,
    uniform int ranks)
{
    uniform int start[34];
    for (uniform int k = 0; k < 34; k++) start[k] = 0;
    for (uniform int pass = 0; pass < 2; pass++)
    {
        for (uniform int x = 0; x < b->n; x++)
            for (uniform int j = 0; j < ranks; j++)
            {
                uniform uint32 head = (uniform uint32)b->recs[BC6R_REC * (BC6R_RECS * x + first + j)];
                uniform uint32 mode = head & 255;
                if (mode == BC6R_NO_SEED) continue;
                uniform int key = mode >= 10 ? 0 : 1 + ((head >> 8) & 31);
                if (pass == 0)
                    start[key + 1]++;
                else
                    list[start[key]++] = ranks * x + j;
            }
        if (pass == 0)
            for (uniform int k = 1; k < 34; k++) start[k] += start[k - 1];
    }
    return start[33];
}

// Pass 2 (final: pass 4), the value route: each job moved against its own error, up to BC6R_POLISH sweeps of
// bc6r_polish_move for a chosen seed, up to 8 sweeps of the joint moves for a block's state (final). A job leaves after
// its first sweep without an accepted move: each sweep runs over the jobs the last one changed. The first list (list1,
// last) is never rewritten (the test hooks read it after the call); later sweeps compact list2 in place, which is safe
// because a gang reads its entries before it stores and a store never passes the read position. An accepted move of a
// state marks it changed.
noinline void bc6r_value_sweeps(const uniform bc6r_band* uniform b, uniform int jobs, uniform bool final)
{
    uniform int sweeps = final ? 8 : BC6R_POLISH;
    uniform int moves = final ? BC6R_JOINT_MOVES : BC6R_POLISH_MOVES;
    uniform const uint32* uniform list = final ? b->last : b->list1;
    for (uniform int sweep = 0; sweep < sweeps && jobs > 0; sweep++)
    {
        uniform int kept = 0;
        foreach (i = 0 ... jobs)
        {
            uint32 job = list[i];
            int xx = final ? (int)job : (int)(job / BC6R_PTOP);
            int at = bc6r_rec_at(xx, final ? 8 : (int)(job % BC6R_PTOP));
            bc6r_model m;
            uint64 err[2];
            uint32 slot = bc6r_rec_get(&m, err, b->recs, at);
            float sv[48];
            for (uniform int k = 0; k < 48; k++) sv[k] = b->value_src[xx * 48 + k];
            uint64 elo[16];
            uint64 ehi[16];
            bc6r_value_errors(elo, ehi, &m, sv, b->fp_barrier);
            uint64 bytes[2];
            bool accepted = false;
            for (uniform int q = 0; q < moves; q++)
            {
                uniform bc6r_move mv;
                if (final)
                    mv = bc6r_joint_move(q);
                else
                    mv = bc6r_polish_move(q);
                bc6r_model cand;
                bool valid = bc6r_regions[m.mode] >= mv.regions;
                if (valid) valid = bc6r_moved(&cand, &m, &mv);
                if (bc6r_try_move(&m, elo, ehi, err, bytes, &cand, valid, mv.rmask, sv, b->fp_barrier))
                    accepted = true;
            }
            if (accepted)
            {
                bc6r_rec_put(b->recs, at, &m, final ? (slot | BC6R_CHANGED) : slot, err);
                if (sweep + 1 < sweeps) kept += packed_store_active(&b->list2[kept], job);
            }
        }
        list = b->list2;
        jobs = kept;
    }
}

// The pick of rrefine's re-pick on lanes where run: the least (error, slot) among block xx's records that beat the
// block's error err replaces cur, with its error. Returns whether one did. The slot decides between equal errors
// because rrefine offers the seeds in slot order.
inline bool bc6r_value_winner(varying bc6r_model* uniform cur, uint64 err[2], bool run,
    const uniform bc6r_band* uniform b, int xx)
{
    int win = -1;
    uint32 wslot = 0;
    uint64 werr[2];
    werr[0] = 0;
    werr[1] = 0;
    for (uniform int j = 0; j < BC6R_PTOP; j++)
    {
        if (run)
        {
            int at = bc6r_rec_at(xx, j);
            uint32 head = (uint32)b->recs[at];
            if ((head & 255) != BC6R_NO_SEED)
            {
                uint64 e[2];
                e[0] = b->recs[at + 5];
                e[1] = b->recs[at + 6];
                uint32 slot = head >> 16;
                if (bc6r_less(e, err) &&
                    (win < 0 || bc6r_less(e, werr) || (!bc6r_less(werr, e) && slot < wslot)))
                {
                    win = j;
                    wslot = slot;
                    werr[0] = e[0];
                    werr[1] = e[1];
                }
            }
        }
    }
    bool won = win >= 0;
    if (won) bc6r_rec_get(cur, err, b->recs, bc6r_rec_at(xx, win));
    return won;
}

// The neighbour moves in rrefine's order (search.rs Search::neigh), k in 0 .. BC6R_NEIGH_MOVES: endpoint (k / 12) % 2
// of region k / 24 on channel (k / 4) % 3 by bc6r_deltas[k % 4], re-indexing that region. Per sweep a two-region block
// tries 48 candidates and a one-region block 24 (hand values).
#define BC6R_NEIGH_MOVES 48
inline uniform bc6r_move bc6r_neigh(uniform int k)
{
    uniform bc6r_move mv;
    uniform int r = k / 24;
    for (uniform int q = 0; q < 4; q++) mv.sign[q] = 0;
    mv.sign[2 * r + (k / 12) % 2] = 1;
    mv.channels = 1 << ((k / 4) % 3);
    mv.d = bc6r_deltas[k & 3];
    mv.rmask = 1 << r;
    mv.regions = r + 1;
    return mv;
}

// The 39 tones of the halves h[0 .. 3] (R, G, B; each at most 0x7BFF) into p, channel-major: p[13 * c + exposure].
inline void bc6r_tones(double p[], uniform const double tones[], const uint32 h[])
{
    for (uniform int c = 0; c < 3; c++)
        for (uniform int x = 0; x < 13; x++) p[13 * c + x] = tones[h[c] * 13 + x];
}

// One texel's HDR error (metric.rs Hdr::texel) from prepared tones (bc6r_tones) of the source s and a decode d, in
// bc6r_hdr_texel's order: exposures outer, channels inner, one running f64 sum from 0.
inline double bc6r_hdr_pre(const double s[], const double d[], uniform int64 fp_barrier)
{
    double acc = 0;
    for (uniform int x = 0; x < 13; x++)
        for (uniform int c = 0; c < 3; c++)
        {
            double diff = s[13 * c + x] - d[13 * c + x];
            acc = acc + bc6r_bar(diff * diff, fp_barrier);
        }
    return acc;
}

// rrefine's first_least (metric.rs, the HDR metric's select): the first of palette entries 0 .. lim of pp (39 prepared
// tones each) with the least HDR error against the prepared source texel s; that error in e.
inline int bc6r_hdr_select(double &e, const double s[], const double pp[], int lim, uniform int64 fp_barrier)
{
    int best = 0;
    double least = 0;
    for (uniform int k = 0; k < 16; k++)
    {
        if (k < lim)
        {
            double ek = bc6r_hdr_pre(s, &pp[39 * k], fp_barrier);
            if (k == 0 || ek < least)
            {
                best = k;
                least = ek;
            }
        }
    }
    e = least;
    return best;
}

// rrefine's fold (metric.rs) of 16 HDR texel errors: ((0 + e0) + e1) + ... + e15. Neither this fold nor the texel's
// chain of 39 squares carries a barrier: only the squares do. The order of each compiled sum is one fixed chain per
// target, read in the assembly and pinned bit for bit against rrefine by the_base_error_is_summed_in_rusts_order
// (tests/bc6h_refine.rs) for the pick pass's base error, the winners' errors and the guard floors; a regeneration that
// changes an order shows there. Two sums are not seen: the seed pass's base error (it only admits the reserve), and the
// block pass's fresh error, which only decides whether a changed state is written and never reaches record 8 or an
// output (the state errors the test sees are the polish's and the sweeps' sums, and the written bytes show fresh's
// decision, not its bits). Their assembly was read when this note was written (Note PC2).
inline double bc6r_hdr_fold(const double terr[16])
{
    double acc = 0;
    for (uniform int t = 0; t < 16; t++) acc = acc + terr[t];
    return acc;
}

// rrefine's Hdr::better (metric.rs): lower, and at most old * (1 - 2^-40) (the constant is exact; the product only
// feeds a compare).
inline bool bc6r_hdr_better(double now, double old, uniform int64 fp_barrier)
{
    uniform double margin = doublebits((uniform unsigned int64)0x3FEFFFFFFFFFE000);
    return now < old && now <= bc6r_bar(old * margin, fp_barrier);
}

// rrefine's PeakGuard::admits (guard.rs) of m's decode: every texel of qmask at or above its floor, and the block's
// peak luminance at or above max_floor.
inline bool bc6r_admits(const varying bc6r_model* uniform m, const float floors[16], float max_floor, uint32 qmask,
    uniform int64 fp_barrier)
{
    uint32 d[48];
    bc6r_decode(d, m);
    bool ok = true;
    float peak = 0;
    for (uniform int t = 0; t < 16; t++)
    {
        float v = bc6r_lum(&d[3 * t], fp_barrier);
        if (((qmask >> t) & 1) != 0 && v < floors[t]) ok = false;
        peak = max(peak, v);
    }
    return ok && peak >= max_floor;
}

// rrefine's reindex_regions (search.rs) on the HDR metric: each texel of a region in rmask takes the first of its palette
// entries with the least HDR error (bc6r_hdr_select) and that error in terr; then normalise_anchors, with texel 0's
// lower-half retry as in bc6r_reindex. sp: the block's 16 source texels, 39 prepared tones each. False when no anchor
// form is valid; m is then unspecified. The regions take turns in one prepared palette (pp), region 0 last, so its
// entries are still there for the retry. Cost: per region in rmask, n x 39 tone loads, then n HDR texel errors per
// re-indexed texel (n = 16 entries on one region, 8 on two).
inline bool bc6r_hdr_reindex(varying bc6r_model* uniform m, double terr[16], const double sp[],
    uniform const double tones[], uniform int rmask, uniform int64 fp_barrier)
{
    bool two = bc6r_regions[m->mode] == 2;
    int n = two ? 8 : 16;
    int half = n >> 1;
    double pp[16 * 39];
    for (uniform int r = 1; r >= 0; r--)
    {
        if (((rmask >> r) & 1) != 0 && (r == 0 || two))
        {
            uint32 pal[48];
            bc6r_palette(pal, m, r);
            for (uniform int k = 0; k < 16; k++)
                if (k < n) bc6r_tones(&pp[39 * k], tones, &pal[3 * k]);
            for (uniform int t = 0; t < 16; t++)
                if (bc6r_region_of(m, t) == r) m->idx[t] = bc6r_hdr_select(terr[t], &sp[39 * t], pp, n, fp_barrier);
        }
    }
    bc6r_model nm;
    bool ok = bc6r_normalise_anchors(&nm, m);
    if (!ok && (rmask & 1) != 0 && m->idx[0] >= half)
    {
        m->idx[0] = bc6r_hdr_select(terr[0], &sp[0], pp, half, fp_barrier);
        ok = bc6r_normalise_anchors(&nm, m);
    }
    if (ok) *m = nm;
    return ok;
}

// rrefine's try_move (search.rs) on the peak route, on lanes where live: the delta pre-filter of bc6r_try_move, the HDR
// re-index, a block error better than err by Hdr::better's margin, admission by the guard floors (of the base's decode),
// then pack; the candidate then becomes the current model with its texel errors, error and bytes. Returns whether it
// did.
inline bool bc6r_hdr_try_move(varying bc6r_model* uniform cur, double terr[16], double &err, uint64 bytes[2],
    varying bc6r_model* uniform cand, bool live, uniform int rmask, const double sp[], uniform const double tones[],
    const float floors[16], float max_floor, uint32 qmask, uniform int64 fp_barrier)
{
    bool ok = live;
    if (ok)
    {
        bc6r_model swapped = *cand;
        for (uniform int c = 0; c < 3; c++)
        {
            swapped.ep[0][0][c] = cand->ep[0][1][c];
            swapped.ep[0][1][c] = cand->ep[0][0][c];
        }
        ok = bc6r_delta_fits(cand) || ((rmask & 1) != 0 && bc6r_delta_fits(&swapped));
    }
    double nerr[16];
    if (ok)
    {
        for (uniform int t = 0; t < 16; t++) nerr[t] = terr[t];
        ok = bc6r_hdr_reindex(cand, nerr, sp, tones, rmask, fp_barrier);
    }
    double e = 0;
    if (ok)
    {
        e = bc6r_hdr_fold(nerr);
        ok = bc6r_hdr_better(e, err, fp_barrier);
    }
    if (ok) ok = bc6r_admits(cand, floors, max_floor, qmask, fp_barrier);
    uint64 packed[2];
    if (ok) ok = bc6r_pack(packed, cand);
    if (ok)
    {
        *cur = *cand;
        for (uniform int t = 0; t < 16; t++) terr[t] = nerr[t];
        err = e;
        bytes[0] = packed[0];
        bytes[1] = packed[1];
    }
    return ok;
}

// repick.rs rank_partitions on the HDR metric: bc6r_rank_partitions with each texel at the first of the region's 8
// entries of least HDR error (bc6r_hdr_select) and each region's sum running in texel order from 0. score[p]: the f64
// sum of the two regions' best errors as its bits, high word 0. sp: the source's prepared tones. Cost: as
// bc6r_rank_partitions, each evaluation 39 terms, and 8 x 39 tone loads per region and diagonal.
inline void bc6r_hdr_rank_partitions(uint64 score[32][2], int diagonal[32], const uint32 s[48], const double sp[],
    uniform const double tones[], uniform int64 fp_barrier)
{
    uniform int epb = bc6r_epb[BC6R_RANK_MODE];
    for (uniform int p = 0; p < 32; p++)
    {
        uniform uint32 pattern = bc6r_patterns[p];
        uint32 lo[2][3];
        uint32 hi[2][3];
        bc6r_bounds(lo, hi, s, pattern);
        bc6r_model m;
        m.mode = BC6R_RANK_MODE;
        m.part = p;
        for (uniform int i = 0; i < 12; i++) m.ep[i / 6][(i / 3) & 1][i % 3] = 0;
        for (uniform int t = 0; t < 16; t++) m.idx[t] = 0;
        double total[2];
        diagonal[p] = 0;
        for (uniform int r = 0; r < 2; r++)
        {
            int q[2][3];
            bc6r_quantise(q, lo[r], hi[r], epb);
            double best = 0;
            for (uniform int d = 0; d < 4; d++)
            {
                bc6r_orient(&m, r, q, d);
                uint32 pal[48];
                bc6r_palette(pal, &m, r);
                double pp[8 * 39];
                for (uniform int k = 0; k < 8; k++) bc6r_tones(&pp[39 * k], tones, &pal[3 * k]);
                double e = 0;
                for (uniform int t = 0; t < 16; t++)
                {
                    if (((pattern >> (2 * t)) & 3) == r)
                    {
                        double x;
                        bc6r_hdr_select(x, &sp[39 * t], pp, 8, fp_barrier);
                        // Barred so fast-math keeps Rust's association.
                        e = bc6r_bar(e + x, fp_barrier);
                    }
                }
                if (d == 0 || e < best)
                {
                    best = e;
                    diagonal[p] = (diagonal[p] & ~(3 << (2 * r))) | (d << (2 * r));
                }
            }
            total[r] = best;
        }
        score[p][0] = intbits(total[0] + total[1]);
        score[p][1] = 0;
    }
}

// repick.rs prepare_seed on the HDR metric: m projected (bc6r_project_seed), re-indexed on every region
// (bc6r_hdr_reindex) and packed; its block error in err. False: no seed.
inline bool bc6r_hdr_prepare_seed(varying bc6r_model* uniform m, double &err, const double sp[],
    uniform const double tones[], uniform int64 fp_barrier)
{
    bc6r_project_seed(m);
    double terr[16];
    for (uniform int t = 0; t < 16; t++) terr[t] = 0;
    bool ok = bc6r_hdr_reindex(m, terr, sp, tones, 3, fp_barrier);
    uint64 packed[2];
    if (ok) ok = bc6r_pack(packed, m);
    err = bc6r_hdr_fold(terr);
    return ok;
}

// The first half of rrefine's re-pick (repick.rs Search::repick) on the peak route: bc6r_value_seeds on the HDR metric
// (bc6r_hdr_rank_partitions, bc6r_hdr_prepare_seed), no guard asked. s: the source's halves; sp: their prepared tones.
// Per block: the ranking and seeds as bc6r_value_seeds, each texel-entry evaluation 39 terms.
inline void bc6r_hdr_seeds(int chosen[BC6R_PTOP], bc6r_seed seeds[BC6R_SEEDS], const uint32 s[48], const double sp[],
    uniform const double tones[], uniform int64 fp_barrier)
{
    uint64 score[32][2];
    int diagonal[32];
    bc6r_hdr_rank_partitions(score, diagonal, s, sp, tones, fp_barrier);
    int top[BC6R_PARTS];
    bc6r_top_parts(top, score);

    uint32 lo[2][3];
    uint32 hi[2][3];
    int diag = 0;
    bc6r_model best;
    uint64 best_err[2];
    bool have = false;
    for (uniform int i = 0; i < 12; i++) best.ep[i / 6][(i / 3) & 1][i % 3] = 0;
    for (uniform int t = 0; t < 16; t++) best.idx[t] = 0;
    best.mode = 0;
    best.part = 0;
    best_err[0] = 0;
    best_err[1] = 0;
    for (uniform int i = 0; i < BC6R_SEED_TRIES; i++)
    {
        uniform bool two = i < BC6R_TWO_SEEDS;
        uniform int one = i - BC6R_TWO_SEEDS;
        uniform int mode = two ? i % 10 : 10 + one / 4;
        uniform int epb = bc6r_epb[mode];
        if (two && i % 10 == 0)
        {
            int p = top[i / 10];
            bc6r_bounds(lo, hi, s, bc6r_patterns[p]);
            diag = diagonal[p];
        }
        if (i == BC6R_TWO_SEEDS) bc6r_bounds(lo, hi, s, 0);
        bc6r_model m;
        m.mode = mode;
        m.part = two ? top[i / 10] : 0;
        for (uniform int k = 0; k < 12; k++) m.ep[k / 6][(k / 3) & 1][k % 3] = 0;
        for (uniform int t = 0; t < 16; t++) m.idx[t] = 0;
        int q[2][3];
        for (uniform int r = 0; r < (two ? 2 : 1); r++)
        {
            bc6r_quantise(q, lo[r], hi[r], epb);
            bc6r_orient(&m, r, q, two ? (diag >> (2 * r)) & 3 : one & 3);
        }
        double ed;
        bool ok = bc6r_hdr_prepare_seed(&m, ed, sp, tones, fp_barrier);
        uint64 e[2];
        e[0] = intbits(ed);
        e[1] = 0;
        if (two)
        {
            bc6r_seed_put(&seeds[i], &m, e, ok);
        }
        else
        {
            if ((one & 3) == 0) have = false;
            if (ok && (!have || bc6r_less(e, best_err)))
            {
                best = m;
                best_err[0] = e[0];
                best_err[1] = e[1];
                have = true;
            }
            if ((one & 3) == 3) bc6r_seed_put(&seeds[BC6R_TWO_SEEDS + one / 4], &best, best_err, have);
        }
    }

    bc6r_polish_set(chosen, seeds);
}

// Pass 1 of the peak route (Note PC1): every live block's guard floors go in the band's floors; with the re-pick, the
// chosen seeds of every block that re-picks go in records 0 to 7 as on the value route, and the reserve in record 8: the
// first least of the seeds not chosen that beat the block's error by Hdr::better's margin and pass the guard with the
// base's floors. An unchosen seed never changes, so it is judged once here; a chosen one is judged after its polish, in
// bc6r_hdr_winner. One loop body under a mask: foreach compiles a second one for the last gang, and the two frames
// together pass the stack limit on AVX-512.
noinline void bc6r_hdr_seed_pass(const uniform bc6r_band* uniform b)
{
    for (uniform int first = 0; first < b->n; first += programCount)
    {
        int xx = first + programIndex;
        if (xx < b->n)
        {
            for (uniform int j = 0; j < BC6R_RECS; j++) b->recs[bc6r_rec_at(xx, j)] = BC6R_NO_SEED;
            uint64 base[2];
            bc6r_block_bytes(base, b->blocks, xx);
            bc6r_model m;
            if (bc6r_unpack(&m, base) && (b->flags[xx] & 1) == 0)
            {
                uint32 s[48];
                bc6r_load(s, b->src, xx);
                uint32 d[48];
                bc6r_decode(d, &m);
                float floors[16];
                uint32 qmask = b->qmask[xx];
                float max_floor = bc6r_floors(floors, s, d, qmask, b->mip_peak, b->fp_barrier);
                for (uniform int t = 0; t < 16; t++) b->floors[BC6R_FLOOR_AT(xx) + t] = floors[t];
                b->floors[BC6R_FLOOR_AT(xx) + 16] = max_floor;
                if (b->repicks && (b->flags[xx] & 2) == 0)
                {
                    double sp[16 * 39];
                    for (uniform int t = 0; t < 16; t++) bc6r_tones(&sp[39 * t], b->tones, &s[3 * t]);
                    int chosen[BC6R_PTOP];
                    bc6r_seed seeds[BC6R_SEEDS];
                    bc6r_hdr_seeds(chosen, seeds, s, sp, b->tones, b->fp_barrier);
                    uint64 taken[2];
                    taken[0] = 0;
                    taken[1] = 0;
                    for (uniform int j = 0; j < BC6R_PTOP; j++)
                    {
                        int k = chosen[j];
                        if (k >= 0)
                        {
                            bc6r_seed rec = seeds[k];
                            bc6r_model sm;
                            bc6r_seed_get(&sm, &rec);
                            bc6r_rec_put(b->recs, bc6r_rec_at(xx, j), &sm, (uint32)k, rec.err);
                            if (k >= 64)
                                taken[1] |= (uint64)1 << (k - 64);
                            else
                                taken[0] |= (uint64)1 << k;
                        }
                    }
                    double terr[16];
                    for (uniform int t = 0; t < 16; t++)
                        terr[t] = bc6r_hdr_texel(b->tones, &s[3 * t], &d[3 * t], b->fp_barrier);
                    double e0 = bc6r_hdr_fold(terr);
                    int win = -1;
                    double werr = 0;
                    for (uniform int k = 0; k < BC6R_SEEDS; k++)
                    {
                        double e = doublebits(seeds[k].err[0]);
                        bool ok = seeds[k].mode != BC6R_NO_SEED && ((taken[k >> 6] >> (k & 63)) & 1) == 0 &&
                            (win < 0 || e < werr) && bc6r_hdr_better(e, e0, b->fp_barrier);
                        if (ok)
                        {
                            bc6r_model sm;
                            bc6r_seed_get(&sm, &seeds[k]);
                            ok = bc6r_admits(&sm, floors, max_floor, qmask, b->fp_barrier);
                        }
                        if (ok)
                        {
                            win = k;
                            werr = e;
                        }
                    }
                    if (win >= 0)
                    {
                        bc6r_seed rec = seeds[win];
                        bc6r_model sm;
                        bc6r_seed_get(&sm, &rec);
                        bc6r_rec_put(b->recs, bc6r_rec_at(xx, 8), &sm, (uint32)win, rec.err);
                    }
                }
            }
        }
    }
}

// bc6r_value_sweeps on the peak route: every move is under the guard and the margin; the final sweeps try the neighbour
// moves (items 0x02), then the joint moves (items 0x08). A job loads its block's halves, floors and mask and rebuilds the
// block's 624 source tones each time it is loaded; the tones are not kept between jobs.
noinline void bc6r_hdr_sweeps(const uniform bc6r_band* uniform b, uniform int jobs, uniform bool final)
{
    uniform int sweeps = final ? 8 : BC6R_POLISH;
    uniform int moves = final ? BC6R_NEIGH_MOVES + BC6R_JOINT_MOVES : BC6R_POLISH_MOVES;
    uniform const uint32* uniform list = final ? b->last : b->list1;
    for (uniform int sweep = 0; sweep < sweeps && jobs > 0; sweep++)
    {
        uniform int kept = 0;
        foreach (i = 0 ... jobs)
        {
            uint32 job = list[i];
            int xx = final ? (int)job : (int)(job / BC6R_PTOP);
            int at = bc6r_rec_at(xx, final ? 8 : (int)(job % BC6R_PTOP));
            bc6r_model m;
            uint64 re[2];
            uint32 slot = bc6r_rec_get(&m, re, b->recs, at);
            uint32 s[48];
            bc6r_load(s, b->src, xx);
            double sp[16 * 39];
            for (uniform int t = 0; t < 16; t++) bc6r_tones(&sp[39 * t], b->tones, &s[3 * t]);
            uint32 d[48];
            bc6r_decode(d, &m);
            double terr[16];
            for (uniform int t = 0; t < 16; t++)
                terr[t] = bc6r_hdr_texel(b->tones, &s[3 * t], &d[3 * t], b->fp_barrier);
            float floors[16];
            for (uniform int t = 0; t < 16; t++) floors[t] = b->floors[BC6R_FLOOR_AT(xx) + t];
            float max_floor = b->floors[BC6R_FLOOR_AT(xx) + 16];
            uint32 qmask = b->qmask[xx];
            double err = doublebits(re[0]);
            uint64 bytes[2];
            bool accepted = false;
            for (uniform int q = 0; q < moves; q++)
            {
                uniform bc6r_move mv;
                if (!final)
                {
                    mv = bc6r_polish_move(q);
                }
                else
                {
                    uniform bool neigh = q < BC6R_NEIGH_MOVES;
                    if ((b->items & (neigh ? 0x02 : 0x08)) == 0) continue;
                    if (neigh)
                        mv = bc6r_neigh(q);
                    else
                        mv = bc6r_joint_move(q - BC6R_NEIGH_MOVES);
                }
                bc6r_model cand;
                bool valid = bc6r_regions[m.mode] >= mv.regions;
                if (valid) valid = bc6r_moved(&cand, &m, &mv);
                if (bc6r_hdr_try_move(&m, terr, err, bytes, &cand, valid, mv.rmask, sp, b->tones, floors, max_floor,
                        qmask, b->fp_barrier))
                    accepted = true;
            }
            if (accepted)
            {
                re[0] = intbits(err);
                re[1] = 0;
                bc6r_rec_put(b->recs, at, &m, final ? (slot | BC6R_CHANGED) : slot, re);
                if (sweep + 1 < sweeps) kept += packed_store_active(&b->list2[kept], job);
            }
        }
        list = b->list2;
        jobs = kept;
    }
}

// bc6r_value_winner on the peak route: each of block xx's 9 records is admitted on its own, by its error beating err
// (the base's) by Hdr::better's margin and by its decode passing the guard with the base's floors. The least (error,
// slot) of those replaces cur, with its error; none leaves them. rrefine offers the seeds in slot order and keeps the
// first of least error, which is the least (error, slot).
inline bool bc6r_hdr_winner(varying bc6r_model* uniform cur, double &err, bool run, const float floors[16],
    float max_floor, uint32 qmask, const uniform bc6r_band* uniform b, int xx)
{
    int win = -1;
    uint32 wslot = 0;
    double werr = 0;
    for (uniform int j = 0; j < BC6R_RECS; j++)
    {
        if (run)
        {
            int at = bc6r_rec_at(xx, j);
            uint32 head = (uint32)b->recs[at];
            if ((head & 255) != BC6R_NO_SEED)
            {
                double e = doublebits(b->recs[at + 5]);
                uint32 slot = head >> 16;
                bool ok = bc6r_hdr_better(e, err, b->fp_barrier) &&
                    (win < 0 || e < werr || (e == werr && slot < wslot));
                if (ok)
                {
                    bc6r_model sm;
                    uint64 se[2];
                    bc6r_rec_get(&sm, se, b->recs, at);
                    ok = bc6r_admits(&sm, floors, max_floor, qmask, b->fp_barrier);
                }
                if (ok)
                {
                    win = j;
                    wslot = slot;
                    werr = e;
                }
            }
        }
    }
    bool won = win >= 0;
    if (won)
    {
        uint64 se[2];
        bc6r_rec_get(cur, se, b->recs, bc6r_rec_at(xx, win));
        err = werr;
    }
    return won;
}

// Pass 3: per block the pick, into the state record (record 8), which holds the winner or else the base's model, its
// error, and BC6R_CHANGED when a record won (record 8 holds the reserve until it is read here); and the base's error
// into record 0, whose seed is done with. A block that is not live gets no state. Without the re-pick (items 0x10) no record is read.
noinline void bc6r_pick_pass(const uniform bc6r_band* uniform b)
{
    foreach (xx = 0 ... b->n)
    {
        uint64 base[2];
        bc6r_block_bytes(base, b->blocks, xx);
        bc6r_model m;
        bool live = bc6r_unpack(&m, base) && (b->flags[xx] & 1) == 0;
        int at = bc6r_rec_at(xx, 8);
        if (live)
        {
            bool repick = b->repicks && (b->flags[xx] & 2) == 0;
            uint64 e0[2];
            uint64 err[2];
            bool won;
            if (b->peak)
            {
                uint32 s[48];
                bc6r_load(s, b->src, xx);
                uint32 d[48];
                bc6r_decode(d, &m);
                double e = 0;
                for (uniform int t = 0; t < 16; t++)
                    e = e + bc6r_hdr_texel(b->tones, &s[3 * t], &d[3 * t], b->fp_barrier);
                e0[0] = intbits(e);
                e0[1] = 0;
                float floors[16];
                for (uniform int t = 0; t < 16; t++) floors[t] = b->floors[BC6R_FLOOR_AT(xx) + t];
                won = bc6r_hdr_winner(&m, e, repick, floors, b->floors[BC6R_FLOOR_AT(xx) + 16], b->qmask[xx], b, xx);
                err[0] = intbits(e);
                err[1] = 0;
            }
            else
            {
                float sv[48];
                for (uniform int k = 0; k < 48; k++) sv[k] = b->value_src[xx * 48 + k];
                uint64 elo[16];
                uint64 ehi[16];
                bc6r_value_errors(elo, ehi, &m, sv, b->fp_barrier);
                bc6r_fold(e0, elo, ehi);
                err[0] = e0[0];
                err[1] = e0[1];
                won = bc6r_value_winner(&m, err, repick, b, xx);
            }
            bc6r_rec_put(b->recs, at, &m, won ? BC6R_CHANGED : 0, err);
            b->recs[bc6r_rec_at(xx, 0) + 5] = e0[0];
            b->recs[bc6r_rec_at(xx, 0) + 6] = e0[1];
        }
        else
        {
            b->recs[at] = BC6R_NO_SEED;
        }
    }
}

// Pass 5: per block the final check of its state, the write and the probe. A state that changed is written when its
// bytes differ from the base's and a fresh score of its decode beats the base's error in record 0 (search.rs finish);
// the probe reports the block written.
noinline void bc6r_block_pass(const uniform bc6r_band* uniform b)
{
    uniform rgba_surface* uniform src = b->src;
    uniform uint8* uniform blocks = b->blocks;
    uniform const uint8* uniform flags = b->flags;
    uniform bool peak = b->peak;
    uniform const float* uniform value_src = b->value_src;
    uniform const double* uniform tones = b->tones;
    uniform const uint16* uniform qmask = b->qmask;
    uniform float mip_peak = b->mip_peak;
    uniform int64 fp_barrier = b->fp_barrier;
    uniform bc6h_refine_probe* uniform probe = b->probe;
    foreach (xx = 0 ... b->n)
    {
        bool keep = (flags[xx] & 1) != 0;
        uint64 base[2];
        bc6r_block_bytes(base, blocks, xx);

        bc6r_model m;
        bool unpacked = bc6r_unpack(&m, base);
        bool live = unpacked && !keep;
        uint64 packed[2];
        bool repacked = bc6r_pack(packed, &m) && live;

        // The peak route's source halves and the guard floors of the base's decode, for the final check and the probe.
        uint32 s[48];
        float floors[16];
        for (uniform int t = 0; t < 16; t++) floors[t] = 0;
        float max_floor = 0;
        if (peak && live)
        {
            bc6r_load(s, src, xx);
            uint32 d[48];
            bc6r_decode(d, &m);
            max_floor = bc6r_floors(floors, s, d, qmask[xx], mip_peak, fp_barrier);
        }

        // The model of the block written: the state's, or the base's.
        bc6r_model fin = m;
        if (b->recs != NULL && live)
        {
            bc6r_model cur;
            uint64 err[2];
            uint32 slot = bc6r_rec_get(&cur, err, b->recs, bc6r_rec_at(xx, 8));
            uint64 bytes[2];
            bc6r_pack(bytes, &cur);
            uint64 e0[2];
            e0[0] = b->recs[bc6r_rec_at(xx, 0) + 5];
            e0[1] = b->recs[bc6r_rec_at(xx, 0) + 6];
            bool write = (slot & BC6R_CHANGED) != 0 && (bytes[0] != base[0] || bytes[1] != base[1]);
            if (write)
            {
                if (peak)
                {
                    uint32 f[48];
                    bc6r_decode(f, &cur);
                    double fresh = 0;
                    for (uniform int t = 0; t < 16; t++)
                        fresh = fresh + bc6r_hdr_texel(tones, &s[3 * t], &f[3 * t], fp_barrier);
                    write = bc6r_hdr_better(fresh, doublebits(e0[0]), fp_barrier);
                }
                else
                {
                    float sv[48];
                    for (uniform int k = 0; k < 48; k++) sv[k] = value_src[xx * 48 + k];
                    uint64 flo[16];
                    uint64 fhi[16];
                    bc6r_value_errors(flo, fhi, &cur, sv, fp_barrier);
                    uint64 fresh[2];
                    bc6r_fold(fresh, flo, fhi);
                    write = bc6r_less(fresh, e0);
                }
            }
            if (write)
            {
                for (uniform int i = 0; i < 16; i++) blocks[xx * 16 + i] = (uint8)(bytes[i >> 3] >> (8 * (i & 7)));
                fin = cur;
            }
        }

        if (probe != NULL)
        {
            uint64 value[2];
            value[0] = 0;
            value[1] = 0;
            double hdr = 0;
            if (live)
            {
                uint32 d[48];
                bc6r_decode(d, &fin);
                if (!peak)
                {
                    for (uniform int t = 0; t < 16; t++)
                    {
                        float sv[3];
                        for (uniform int c = 0; c < 3; c++) sv[c] = value_src[xx * 48 + 3 * t + c];
                        bc6r_value_texel(value, sv, &d[3 * t], fp_barrier);
                    }
                }
                else
                {
                    // rrefine's fold: ((0 + e0) + e1) + ... + e15.
                    for (uniform int t = 0; t < 16; t++)
                        hdr = hdr + bc6r_hdr_texel(tones, &s[3 * t], &d[3 * t], fp_barrier);
                }
            }
            probe[xx].value_err[0] = value[0];
            probe[xx].value_err[1] = value[1];
            probe[xx].hdr_err = hdr;
            for (uniform int t = 0; t < 16; t++) probe[xx].floor[t] = floors[t];
            probe[xx].max_floor = max_floor;
            probe[xx].status = (!keep && !unpacked) ? 1 : 0;
            for (uniform int i = 0; i < 16; i++)
                probe[xx].repacked[i] = repacked ? (uint8)(packed[i >> 3] >> (8 * (i & 7))) : (uint8)0;
        }
    }
}

///////////////////////////////////////////////////////////
//					 ETC encoding

// The BC6H Max refine over one 4-row band, its blocks rewritten in place; a block that does not unpack is left.
// flags[b]: bit 0 leaves block b (no search, its probe all zero); bit 1 no re-pick for block b. items: 0x02 neighbour,
// 0x08 joint, 0x10 re-pick. The value route (peak false) scores value_src, 48 scaled stored values per block, runs the
// re-pick when items has 0x10 (seeded from the band's halves, which must be the stored values' binary16 halves) and the
// joint sweeps when it has 0x08; the peak route scores the band's halves (each at most 0x7BFF) through tones, guards the
// qualifying texels of qmask (one per block) with mip_peak, and runs the re-pick when items has 0x10, the neighbour
// sweeps when it has 0x02 and the joint sweeps when it has 0x08. probe may be NULL; otherwise per block: the error of the
// block written (value_err on the value route, hdr_err on the peak route), on the peak route the guard floors of the
// base's decode (floor, max_floor), status 1 for a block that does not unpack (the rest of its probe 0), and
// pack(unpack(base)).
// scratch: 80 words per block (the layout is at BC6R_REC), which the host gives exactly when items has a bit the route
// reads: 0x18 on the value route, 0x1A on the peak route; NULL otherwise, and the blocks are only probed.
export void RefineBlocksBC6H_ispc(uniform rgba_surface src[], uniform uint8 blocks[], uniform const uint8 flags[],
    uniform bool peak, uniform const float value_src[], uniform const double tones[], uniform const uint16 qmask[],
    uniform float mip_peak, uniform int items, uniform int64 fp_barrier, uniform bc6h_refine_probe probe[],
    uniform uint64 scratch[])
{
    uniform bc6r_band b;
    b.src = src;
    b.blocks = blocks;
    b.flags = flags;
    b.peak = peak;
    b.value_src = value_src;
    b.tones = tones;
    b.qmask = qmask;
    b.mip_peak = mip_peak;
    b.items = items;
    b.fp_barrier = fp_barrier;
    b.probe = probe;
    b.n = src->width / 4;
    b.recs = scratch;
    b.list1 = NULL;
    b.list2 = NULL;
    b.floors = NULL;
    b.last = NULL;
    b.repicks = (items & 0x10) != 0;
    if (scratch != NULL)
    {
        b.list1 = (uniform uint32* uniform)&scratch[BC6R_REC * BC6R_RECS * b.n];
        b.list2 = &b.list1[BC6R_PTOP * b.n];
        b.floors = (uniform float* uniform)&b.list2[BC6R_PTOP * b.n];
        b.last = (uniform uint32* uniform)&b.floors[BC6R_FLOOR_AT(b.n)];
        if (peak)
            bc6r_hdr_seed_pass(&b);
        else if (b.repicks)
            bc6r_seed_pass(&b);
        if (b.repicks)
        {
            uniform int jobs = bc6r_sort(&b, b.list1, 0, BC6R_PTOP);
            if (peak)
                bc6r_hdr_sweeps(&b, jobs, false);
            else
                bc6r_value_sweeps(&b, jobs, false);
        }
        bc6r_pick_pass(&b);
        // shortcut: the value route reads only 0x08 and 0x10 (the host's scratch_items agrees); add the neighbour moves to
        // bc6r_value_sweeps when production or rrefine's MaxValue search reads 0x02 there (production sends 0x08 and 0x18).
        if (peak ? (items & 0x0A) != 0 : (items & 0x08) != 0)
        {
            uniform int jobs = bc6r_sort(&b, b.last, 8, 1);
            if (peak)
                bc6r_hdr_sweeps(&b, jobs, true);
            else
                bc6r_value_sweeps(&b, jobs, true);
        }
    }
    bc6r_block_pass(&b);
}
