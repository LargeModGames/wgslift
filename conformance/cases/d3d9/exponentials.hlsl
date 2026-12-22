//! dialect d3d9
//! pixel 32x32
//! input TEXCOORD0: u(-4,4) v(0.1,5)
//! tolerance ulp=32 abs=1e-5
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(exp(p.x), exp2(p.x), log(p.y), log10(p.y));
}
