//! pixel 16x16
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! hlsl 2018
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    bool3 b = float3(p, 0.5) > 0;
    float2 s = p > float2(0, 0.5) ? p : 1 - p;
    return float4(any(b), all(b), s);
}
