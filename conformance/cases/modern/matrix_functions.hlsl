//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// These functions work on each element of a matrix.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float2x2 whole;
    float2x2 part = modf(float2x2(p.xy, 1.5, -2.25), whole);
    bool2x2 b = isnan(part);
    return float4(part._22, whole._11, whole._22, b._11);
}
