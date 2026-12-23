//! dialect d3d9
//! # mul in every shape, a row, and single elements.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2) 1.5 -0.5
//! uniform m44: float4x4 = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 17
//! uniform m23: float2x3 = 1 -2 3 0.5 5 -6
//! tolerance abs=1e-5
float4x4 m44;
float2x3 m23;
float4 main(float4 p : TEXCOORD0) : COLOR0 {
    float4 a = mul(m44, p);
    float4 b = mul(p, m44);
    float2 c = mul(m23, p.xyz);
    float3 d = mul(p.xy, m23);
    float2x2 e = mul(m23, transpose(m23));
    return a + b.wzyx + c.xyxy + float4(d, e[0][1]) + m44[2] + m44._m03_m13_m23_m33;
}
