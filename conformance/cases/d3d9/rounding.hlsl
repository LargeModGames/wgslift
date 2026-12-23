//! dialect d3d9
//! pixel 64x16
//! input TEXCOORD0: u(-8,8) v(-1,1)
//! tolerance ulp=0
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float x = p.x + 0.0625;
    return float4(floor(x) + 10 * ceil(x), frac(x), round(x), trunc(x) + sign(p.y) * 100);
}
