//! compute 1
//! texture color: 2d 8x8 rgba8 mips=3 = noise(12)
//! texture layers: 2darray 4x4x3 rgba32f = noise(13)
//! texture vol: 3d 4x4x4 rgba16f = noise(14)
//! sampler soft: linear mirror
//! output result: float4[256] = 0
//! tolerance abs=1e-5
Texture2D color;
Texture2DArray layers;
Texture3D vol;
SamplerState soft;
RWStructuredBuffer<float4> result;
[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint i : SV_GroupIndex) {
    float2 uv = (id.xy + 0.5) / 4.0 - 0.5;
    result[i] = color.SampleLevel(soft, uv, 0.75);
    result[i + 64] = color.Load(int3(id.xy / 2, 1));
    result[i + 128] = layers.SampleLevel(soft, float3(uv, id.x % 3), 0);
    result[i + 192] = vol.SampleLevel(soft, float3(uv, 0.4), 0);
}
