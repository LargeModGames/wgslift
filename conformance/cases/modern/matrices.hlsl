//! # mul in every shape, with both packings and a scalar operand.
//! pixel 16x16
//! input TEXCOORD0: u(-2,2) v(-2,2) 1.5 -0.5
//! uniform m44: float4x4 = 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 17
//! uniform m23: float2x3 = 1 -2 3 0.5 5 -6
//! uniform r34: float3x4 = 1 0 2 0 0 3 0 -1 4 0 5 6
//! tolerance abs=2e-5
cbuffer Transforms {
    float4x4 m44;
    float2x3 m23;
    row_major float3x4 r34;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float4 a = mul(m44, p) + mul(p, m44).wzyx;
    float2 b = mul(m23, p.xyz);
    float3 c = mul(r34, p) + mul(p.xy, m23);
    float2x4 d = mul(m23, r34);
    float3x3 e = mul(transpose(m23), m23);
    float dots = mul(p.xyz, c) + determinant(e + (float3x3)m44) * 0.01;
    return a + b.xyxy + float4(c, dots) + d[1] + mul(2, e)[0].xyzz;
}
