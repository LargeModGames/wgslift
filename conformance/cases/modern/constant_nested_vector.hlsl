//! pixel 4x4
//! hlsl 2018
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// naga 30 panics when it folds a select with a constructor in a constructor, so a constant choice
// must not print one.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    float4 x = false ? float4(1, 2, 3, 4) : float4(float3(5, 6, 7), 8);
    float y = bool3(true, bool2(false, false)) ? float3(1, 2, 3) : float3(4, 5, 6);
    return p + x * y;
}
