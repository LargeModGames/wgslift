//! dialect d3d9
//! pixel 16x16
//! texture t: 2d 16x16 rgba32f mips=3 = noise(7)
//! sampler t: point clamp
//! input TEXCOORD0: u(0,2) v(0,2) 0 2
sampler2D t;
float4 main(float4 p : TEXCOORD0) : COLOR0 {
    return tex2Dproj(t, p) + 10 * tex2Dbias(t, float4(p.xy * 0.5, 0, 1.2));
}
