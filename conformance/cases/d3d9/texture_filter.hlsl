//! dialect d3d9
//! # Linear weights have 8 bits of fraction.
//! pixel 32x32
//! texture t: 2d 8x8 rgba8 = noise(4)
//! sampler t: linear mirror
//! input TEXCOORD0: u(-1,2) v(-1,2)
//! tolerance abs=1e-5
sampler2D t;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return tex2D(t, p);
}
