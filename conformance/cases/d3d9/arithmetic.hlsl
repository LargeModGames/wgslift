//! dialect d3d9
//! # The driver may fuse a multiply and an add, so the last bits differ.
//! pixel 32x32
//! input TEXCOORD0: u(-8,8) v(-8,8)
//! uniform a: float4 = 1.5 -2.25 0.125 3
//! uniform b: float = 0.75
//! tolerance ulp=1 abs=1e-5
float4 a;
float b;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float4 v = p.xyxy + a;
    v = v * b - a.wzyx;
    v.xy -= v.zw * p;
    v.z = -v.z + p.x * p.y;
    return v;
}
