//! pixel 4x4
//! uniform m: float4 = 1 2 3 4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A swizzle can name an element more than once.
cbuffer C {
    float4 m;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float2x1 one = float2x1(m.xy);
    return float4(one._m10_m10, one._21_11);
}
