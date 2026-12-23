//! # Two targets, an implicit level, the front face and the pixel position.
//! pixel 16x8 targets=2
//! wgsl pixel.wgsl
//! input TEXCOORD1: u(-1,1) v(-1,1) 0.5
//! uniform tint: float4 = 1 2 3 4
//! texture color: 2d 32x32 rgba32f mips=6 = noise(10)
//! sampler soft: linear wrap
//! tolerance abs=1e-5
Texture2D color;
SamplerState soft;
cbuffer Settings { float4 tint; };
struct Output { float4 a : SV_Target0; float4 b : SV_Target1; };
Output main(float4 pos : SV_Position, float3 p : TEXCOORD1, bool front : SV_IsFrontFace) {
    Output o;
    o.a = color.Sample(soft, p.xy) * tint;
    o.b = float4(pos.xy, p.z, front);
    return o;
}
