//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A float2x2 becomes a float4 without a cast, and back.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float2x2 m = p;
    float4 v = m;
    return v + m._21_22_11_12;
}
