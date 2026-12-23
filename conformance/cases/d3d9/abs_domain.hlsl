//! dialect d3d9
//! # pow, log and sqrt read the absolute value of their input.
//! pixel 32x32
//! input TEXCOORD0: u(-4,4) v(-3,3)
//! tolerance ulp=8 abs=1e-5
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(pow(p.x, p.y), sqrt(p.x), log2(p.x), rsqrt(p.y));
}
