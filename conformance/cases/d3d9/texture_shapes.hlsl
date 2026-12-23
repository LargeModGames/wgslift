//! dialect d3d9
//! pixel 16x16
//! texture vol: 3d 8x8x8 rgba8 = noise(5)
//! sampler vol: linear clamp
//! texture sky: cube 8 rgba8 = noise(6)
//! sampler sky: point clamp
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! tolerance abs=1e-5
sampler3D vol;
samplerCUBE sky;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return tex3Dlod(vol, float4(p, 0.3, 0)) + 10 * texCUBElod(sky, float4(p, 0.6, 0));
}
