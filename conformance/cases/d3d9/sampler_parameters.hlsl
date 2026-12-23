//! dialect d3d9
//! # Samplers as parameters, a copy of a sampler and a plain `sampler`.
//! pixel 16x16
//! texture a: 2d 16x16 rgba32f = noise(3)
//! sampler a: point wrap
//! texture b: 2d 8x8 rgba32f = noise(4)
//! sampler b: point clamp
//! texture sky: cube 8 rgba32f = noise(6)
//! sampler sky: point clamp
//! input TEXCOORD0: u(-1,1) v(-1,1)
sampler2D a;
sampler b;
samplerCUBE sky;
float4 level(sampler2D t, float2 uv) { return tex2Dlod(t, float4(uv, 0, 0)); }
float4 read(sampler2D t, float2 uv, float2 step) {
    float4 sum = 0;
    for (int i = -1; i <= 1; i++) sum = sum * 3 + level(t, uv + i * step);
    return sum;
}
float4 read(samplerCUBE t, float3 d) { return texCUBElod(t, float4(d, 0)); }
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    sampler2D copy = a;
    return read(a, p, 0.13) + 50 * read(b, p, 0.21) + 1000 * level(copy, p.yx)
        + 5000 * read(sky, float3(p, 0.6));
}
