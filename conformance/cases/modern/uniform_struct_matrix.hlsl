//! pixel 4x4
//! uniform s.a: float = 1
//! uniform s.m: float2x2 = 2 3 4 5
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// The SPIR-V backend of naga 30 panics when the matrix has two columns.
struct S {
    float a;
    float2x2 m;
};
cbuffer C {
    S s;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float2x2 m = s.m;
    return float4(m[0], m[1]);
}
