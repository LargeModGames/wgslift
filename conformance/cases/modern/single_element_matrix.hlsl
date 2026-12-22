//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! tolerance ulp=2
// A matrix with one element fits every size, like a scalar.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float1x1 m = p.x;
    float4 v = m;
    float2x2 n = m;
    return v + m * p + n._11_12_21_22;
}
