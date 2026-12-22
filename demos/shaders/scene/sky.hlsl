#include "common.hlsli"

TextureCube  g_sky        : register(t2);
SamplerState g_linearWrap : register(s0);

void vsSky(uint vertex : SV_VertexID, out float4 position : SV_Position, out float2 clip : TEXCOORD0)
{
    position = fullscreenTriangle(vertex, 1);
    clip = position.xy;
}

float4 psSky(float4 position : SV_Position, float2 clip : TEXCOORD0) : SV_Target
{
    float4 far = mul(g_invViewProj, float4(clip, 1, 1));
    return float4(g_sky.SampleLevel(g_linearWrap, far.xyz / far.w - g_eye, 0).rgb, 0);
}
