//! dialect d3d9
//! pixel 32x32
//! input TEXCOORD0: u(-16,16) v(1,9)
//! tolerance abs=1e-5
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(fmod(p.x, 3), p.x % p.y, fmod(p.y, -2.5), p.y);
}
