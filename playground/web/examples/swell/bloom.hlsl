// The glow around bright parts: ever smaller pictures, added up again from the smallest.
#include "common.hlsli"

Texture2D<float4> source : register(t0);
SamplerState linearClamp : register(s0);

// Four samples between the texels weigh 4 x 4 of them with 1 3 3 1.
float4 around(float2 uv, float distance)
{
    float2 size;
    source.GetDimensions(size.x, size.y);
    float2 step = distance / size;
    return 0.25 * (source.SampleLevel(linearClamp, uv + step, 0)
                 + source.SampleLevel(linearClamp, uv - step, 0)
                 + source.SampleLevel(linearClamp, uv + step * float2(1, -1), 0)
                 + source.SampleLevel(linearClamp, uv - step * float2(1, -1), 0));
}

float4 Down(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    return float4(around(uv, 0.75).rgb, 1);
}

// Alpha blending mixes this into the larger picture.
float4 Up(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    return float4(around(uv, 0.5).rgb, 0.62);
}
