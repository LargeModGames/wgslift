//! dialect d3d9
//! # Shader model 3 hardware gives 0 for 0 times infinity.
//! pixel 8x8
//! input TEXCOORD0: u(-4,4) v(0,8)
//! uniform big: float = inf
//! uniform zero: float = 0
//! uniform none: float = 0
float big;
float zero;
float none;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    float r = big * zero;
    float s = dot(float2(big, p.x), float2(zero, p.y));
    float3 n = normalize(float3(zero, zero, zero) * p.x);
    return float4(r, s, n.x, zero / none);
}
