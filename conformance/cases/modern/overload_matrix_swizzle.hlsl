//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// An overloaded function can write to elements of a matrix.
float f(inout float2 v) {
    v += 1;
    return v.x;
}
float f(inout float3x3 m) {
    m[0] += 1;
    return m[0][0];
}
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float3x3 m = 0;
    float r = f(m._12_31);
    return float4(r, m._12_31, f(m));
}
