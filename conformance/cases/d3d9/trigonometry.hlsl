//! dialect d3d9
//! pixel 32x32
//! input TEXCOORD0: u(-6,6) v(-1,1)
//! tolerance ulp=16 abs=2e-6
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float s, c;
    sincos(p.x, s, c);
    return float4(s, c, tan(p.y), sin(p.x) * cos(p.y));
}
