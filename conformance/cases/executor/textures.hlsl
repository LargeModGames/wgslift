//! # Every texture shape, integer texels and a depth comparison.
//! compute 1
//! wgsl textures.wgsl
//! texture plain: 2d 8x8 rgba8 mips=3 = noise(4)
//! texture layers: 2darray 4x4x3 rgba32f = noise(5)
//! texture vol: 3d 4x4x4 rgba16f = noise(6)
//! texture sky: cube 8 rgba8 = noise(7)
//! texture depth: 2d 8x8 depth32f = noise(8)
//! texture ids: 2d 8x8 rgba32u = noise(9)
//! sampler soft: linear mirror
//! sampler hard: point wrap
//! sampler shadow: linear clamp less_equal
//! output result: float4[384] = 0
//! output texels: uint4[64] = 0
//! tolerance abs=1e-5
Texture2D plain;
Texture2DArray layers;
Texture3D vol;
TextureCube sky;
Texture2D<float> depth;
Texture2D<uint4> ids;
SamplerState soft;
SamplerState hard;
SamplerComparisonState shadow;
RWStructuredBuffer<float4> result;
RWStructuredBuffer<uint4> texels;
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint i : SV_GroupIndex) {
    float2 uv = (id.xy + 0.5) / 5.0 - 0.3;
    result[i] = plain.SampleLevel(soft, uv, 0.75);
    result[i + 64] = plain.SampleLevel(hard, uv, 1);
    result[i + 128] = layers.SampleLevel(soft, float3(uv, id.x % 3), 0);
    result[i + 192] = vol.SampleLevel(soft, float3(uv, 0.4), 0);
    result[i + 256] = sky.SampleLevel(soft, float3(uv - float2(0.5, 0.43), (id.x & 1) ? 0.4 : -0.4), 0);
    result[i + 320] = depth.SampleCmpLevelZero(shadow, uv, 0.5);
    texels[i] = ids.Load(int3(id.xy, 0));
}
