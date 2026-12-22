# Research

The measurements behind Tessalith's encoder, mip-filter and coverage choices, by format. Each section gives the date and build it measured. The one-page summary is [Research behind the defaults](../wiki/Research.md); rulings are in [DECISIONS.md](../../.claude/DECISIONS.md).

| Format or topic | Where |
|---|---|
| Method, corpora and metric limits | [Benchmark method](encoder-benchmark.md#method), including [why perceptual metrics don't fit linear data](encoder-benchmark.md#perceptual-metrics-on-linear-data) and the [SSIMULACRA2 rescoring](encoder-benchmark.md#ssimulacra2-rescoring-2026-11-30) |
| Format against encoder | [The format matters more than the encoder](encoder-benchmark.md#the-format-matters-more-than-the-encoder) |
| Archive size (RDO) | [BSA size, texture loss and encode ratios for BC1, BC3 and BC7](rdo.md) |
| BC7 | [Modes, published data, benchmark, normals, `max`](encoder-benchmark.md#bc7); [bc7e tuning and the `max` level](bc7e-tuning.md); [Windows re-check on Skyrim textures](bc7e-tuning.md#windows-re-check-on-skyrim-textures-2026-10-18); [alpha weights against BC3](bc7e-tuning.md#bc7-alpha-weights-against-bc3-2026-10-21); [patch 0005: kernel fixes](bc7e-tuning.md#kernel-fixes-patch-0005-2026-11-25-note-lr), [per-type tuning](bc7e-tuning.md#per-type-tuning-flat-tolerance-and-the-channel-guard-2026-11-23-note-lr), [x16 and the alpha weights again](bc7e-tuning.md#x16-on-colour-and-the-alpha-weights-again-2026-11-24-note-lr), [estimator precision](bc7e-tuning.md#estimator-precision-2026-11-23-note-lr); [per-block direction weights for normal maps](bc7e-tuning.md#direction-aware-weights-for-normal-maps-a1-2026-12-06-note-nl), [3.4 at Max on normal maps against the other encoders](encoder-benchmark.md#tessalith-34-at-max-against-the-bench-2026-12-06-note-nl); [a scalar bc7e (spike S4)](design-overview.md#spike-s4-a-scalar-bc7e-2026-10-09) |
| BC1 and BC3 colour | [Published data, benchmark, decoder model, luma weighting](encoder-benchmark.md#bc1-and-bc3) |
| BC4 family (BC4, BC5, BC3 alpha) | [Benchmark, search radius, normals in BC5 against BC7, Tessalith against the others](encoder-benchmark.md#bc4-and-bc5); [BC4-family block search](bc4-family.md) |
| BC6H | [Published data, benchmark, peak-preserving mode, kernel fixes](encoder-benchmark.md#bc6h-hdr) |
| BC7 and BC6H on CPUs with AVX-512, and without AVX2 | [Speed, bytes and which compiler builds it](avx512-ispc.md) |
| Mips and alpha | [Mip filters, normal maps, data maps, alpha coverage, alpha noise](mipmaps-and-alpha.md); [exact opaque alpha in BC7 (spikes S5, S5b, S6)](encoder-benchmark.md#opaque-bc7-is-not-always-alpha-255); [stray alpha](encoder-benchmark.md#stray-alpha-round-1) |
| Other findings | [RDO](encoder-benchmark.md#rate-distortion-optimisation), [DDS container rules](encoder-benchmark.md#dds-container-rules), [settings that change nothing](encoder-benchmark.md#settings-that-change-nothing), [encode time of the Rust port of rgbcx](encoder-benchmark.md#encode-time-of-the-rust-port-of-rgbcx-2026-11-13-note-hy), [NVTT per-level feeding (spikes S7, S7b)](encoder-benchmark.md#nvtt-per-level-feeding-spikes-s7-and-s7b-2026-10-09-and-13), [encoder maintenance](encoder-benchmark.md#encoder-maintenance-october-2026) |
| Time outside the encoders | [Encode share of the work, cohorts, recorder overhead, work done twice](engine-time.md) |
| Measured mip quality | [Our filter, the 8-bit step and the encoder's share of the decoded error](mipmaps-and-alpha.md#result-7-measured-mip-quality-2026-11-26) |
| Mip filters compared | [Box, tent, Mitchell and Kaiser, anti-ringing, the automatic edge and tent coverage ranking, scored on the decoded output (2026-11-27)](mip-quality.md) |
| Mips of PBR channels | [Roughness and gloss, normal variance (with a render test of its size), specular, metallic, AO, height and the layer weights](pbr-channel-mips.md) |
| The 3D preview's graphics backend | [D3D11, DXVK, D3D12, Vulkan and wgpu: frame and load timings, which compilers take the CS shaders, what each path enables](render3d-backends.md) |
| Design and Skyrim rules | [How Tessalith came about](design-overview.md), including [the CS complex-material gate (spike S8)](design-overview.md#spike-s8-the-cs-complex-material-gate-2026-10-09) and the [phase records](design-overview.md#phase-records-2026-10-09) |
