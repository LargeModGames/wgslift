//! dialect d3d9
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance abs=1e-6
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float f = p.x * p.x + p.y * 3;
    return float4(ddx(f), ddy(f), fwidth(f), ddx(p.x));
}
