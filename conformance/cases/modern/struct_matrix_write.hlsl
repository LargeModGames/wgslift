//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// naga writes such a matrix through a copy of the struct on Direct3D 12.
struct S {
    float2x2 m;
    float a;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    S s;
    s.m = float2x2(p.xy, 3, 4);
    s.a = 5;
    return float4(s.m[0], s.m._22, s.a);
}
