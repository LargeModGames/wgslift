//! dialect d3d9
//! # FXC and the driver use polynomials with different errors.
//! pixel 32x32
//! input TEXCOORD0: u(-1,1) v(-3,3)
//! tolerance abs=1e-3
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    return float4(asin(p.x), acos(p.x), atan(p.y), atan2(p.y, p.x));
}
