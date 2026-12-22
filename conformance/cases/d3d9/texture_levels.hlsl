//! dialect d3d9
//! pixel 16x16
//! texture t: 2d 16x16 rgba32f mips=4 = noise(3)
//! sampler t: point wrap
//! input TEXCOORD0: u(-1,1) v(-1,1)
sampler2D t;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return tex2Dlod(t, float4(p + 0.01, 0, 0)) + 10 * tex2Dlod(t, float4(p + 0.01, 0, 2));
}
