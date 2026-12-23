//! # Every way to read a texture object, with offsets and explicit gradients.
//! pixel 16x16
//! texture color: 2d 16x16 rgba32f mips=4 = noise(9)
//! texture layers: 2darray 8x8x4 rgba32f mips=3 = noise(13)
//! texture depth: 2d 8x8 depth32f = noise(12)
//! texture line1: 1d 16 rgba32f = noise(17)
//! sampler soft: linear wrap
//! sampler hard: point clamp
//! sampler shadow: linear clamp less_equal
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! tolerance abs=1e-3
Texture2D<float4> color;
Texture2DArray<float2> layers;
Texture2D<float> depth;
Texture1D<float3> line1;
SamplerState soft, hard;
SamplerComparisonState shadow;
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    int2 at = int2(pos.xy);
    int which = at.y;
    float2 q = p * 0.5 + 0.5;
    if (which == 0) return color.Sample(hard, q, int2(3, -2));
    if (which == 1) return color.SampleGrad(soft, p, float2(0.3, 0), float2(0, 0.1));
    if (which == 2) return color.SampleGrad(soft, p, float2(0.3, 0), float2(0, 0.1), int2(-8, 7));
    if (which == 3) return color.SampleLevel(soft, p, 0.6, int2(1, 2));
    if (which == 4) return color.Gather(soft, p);
    if (which == 5) return color.GatherGreen(soft, p, int2(2, -3));
    if (which == 6) return color.GatherAlpha(soft, p, int2(1, 0), int2(0, 1), int2(-1, 0), int2(0, -1));
    if (which == 7) return color.Load(int3(at, 1), int2(-3, 1));
    if (which == 8) return color[at] + color.mips[2][at / 4];
    if (which == 9) return layers.SampleLevel(soft, float3(p, at.x * 0.4 - 1), 0.5).xyxy;
    if (which == 10) return layers.Load(int4(at / 2, at.x % 6, 1)).xyxy;
    if (which == 11) return depth.SampleCmpLevelZero(shadow, q, p.x) + depth.GatherCmp(shadow, q, 0.5);
    if (which == 12) return depth.SampleCmpLevelZero(shadow, q, 0.4, int2(1, 1)) + depth.Load(int3(at / 2, 0));
    if (which == 13) return line1.SampleLevel(soft, p.x, 0).xyzz + line1.Load(int2(at.x, 0)).xyzz;
    if (which == 14) { uint w, h, n, m; color.GetDimensions(w, h); layers.GetDimensions(1, m, n, w, h); return float4(w, h, n, m); }
    return color.Load(int3(at - 4, at.x % 5));
}
