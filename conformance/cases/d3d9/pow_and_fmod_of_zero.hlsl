//! # In Direct3D 9 `0 * infinity` is 0, so `pow(x, 0)` is 1 and `fmod(x, 0)` is 0.
//! dialect d3d9
//! pixel 9x9
//! input TEXCOORD0: u(-4.5,4.5) v(-4.5,4.5)
//! tolerance ulp=32 abs=1e-5
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    p = round(p);
    return float4(pow(p.x, p.y), pow(p, float2(0.5, 2.5)) * (p != 0), fmod(p.x, p.y));
}
