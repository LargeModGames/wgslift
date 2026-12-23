//! # For ps_3_0 FXC makes `isnan` false and `isfinite` true, and it tests only `isinf`.
//! dialect d3d9
//! pixel 16x4
//! uniform special: float4 = nan inf -inf 1
//! input TEXCOORD0: u(-8,8) v(-2,2)
float4 special;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float4 x = special * p.x;
    return float4(any(isnan(x)) + 2 * all(isfinite(x)), isinf(x).yzw);
}
