//! dialect d3d9
//! # A quotient is a * rcp(b) in shader model 3.
//! pixel 32x32
//! input TEXCOORD0: u(-8,8) v(1,9)
//! uniform a: float4 = 1 -3 7 0.1
//! tolerance ulp=1
float4 a;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(p.x / p.y, a.x / p.y, a.yz / p.xy);
}
