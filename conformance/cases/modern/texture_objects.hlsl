//! pixel 16x16
//! texture color: 2d 16x16 rgba32f mips=3 = noise(9)
//! texture vol: 3d 8x8x8 rgba8 = noise(10)
//! texture sky: cube 8 rgba8 = noise(11)
//! texture depth: 2d 8x8 depth32f = noise(12)
//! texture ids: 2d 8x8 r32u = noise(13)
//! sampler soft: linear wrap
//! sampler shadow: linear clamp less_equal
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! tolerance abs=2e-5
Texture2D<float4> color;
Texture3D vol;
TextureCube sky;
Texture2D<float> depth;
Texture2D<uint> ids;
SamplerState soft;
SamplerComparisonState shadow;
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float4 r = color.SampleLevel(soft, p, 1.5) + color.Sample(soft, p);
    r += vol.SampleLevel(soft, float3(p, 0.3), 0) + sky.SampleLevel(soft, float3(p, 0.5), 0);
    r.x += depth.SampleCmpLevelZero(shadow, p * 0.5 + 0.5, 0.5);
    r.y += ids.Load(int3(pos.xy / 2, 0));
    r += color.Load(int3(pos.xy / 4, 2));
    return r;
}
