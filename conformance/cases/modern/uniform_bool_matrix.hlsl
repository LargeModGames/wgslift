//! pixel 4x4
//! uniform a: bool2x3 = 1 0 1 0 1 1
//! uniform s.a: bool = 1
//! uniform s.b: bool3 = 0 1 0
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A bool in a constant buffer has 32 bits.
struct S {
    bool a;
    bool3 b;
};
cbuffer C {
    bool2x3 a;
    S s;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(a._12, a._13, s.a, s.b.y);
}
