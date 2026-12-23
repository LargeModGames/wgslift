//! pixel 4x4
//! reference d3d11
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A member of `(S)0`. DXC does not compile it.
struct S {
    float2 a;
    int b;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(p.xy + ((S)0).a, ((S)0).b, 1);
}
