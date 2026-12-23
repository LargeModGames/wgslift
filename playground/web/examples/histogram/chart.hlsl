// The picture, and the counters as three curves over it.
#include "common.hlsli"

Texture2D<float4> picture : register(t0);
ByteAddressBuffer bins    : register(t1);
SamplerState linearClamp  : register(s0);

float2 resolution;

// The counters between two bins, softer than they are.
float3 count(float at)
{
    float3 sum = 0;
    for (int i = -2; i <= 3; i++)
    {
        float place = floor(at) + i;
        float weight = max(0, 1 - abs(at - place) / 3) / 3;
        sum += weight * bins.Load3(12 * (uint)clamp(place, 0, Bins - 1));
    }
    return sum;
}

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float3 color = adjust(picture.Sample(linearClamp, uv).rgb);

    float2 p = (uv - float2(0.04, 0.60)) / float2(0.92, 0.34);
    float2 pixel = 1 / (resolution * float2(0.92, 0.34));
    if (any(p < 0) || any(p > 1))
        return float4(color, 1);

    uint2 size;
    picture.GetDimensions(size.x, size.y);
    // A flat picture has size.x * size.y / Bins in each bin.
    float share = Bins / (float)(size.x * size.y);
    float at = p.x * (Bins - 1);
    float3 height = 1 - exp(-0.45 * count(at) * share);
    float3 inside = saturate((height - (1 - p.y)) / pixel.y + 0.5);
    float3 slope = abs(1 - exp(-0.45 * count(at + 1) * share) - height) * (Bins - 1) * pixel.x / pixel.y;
    float3 edge = saturate(1.6 - abs(height - (1 - p.y)) / pixel.y / sqrt(1 + slope * slope));

    color = lerp(color, 0.03, 0.72);
    color += 0.62 * inside * float3(0.85, 0.75, 1) + 0.5 * edge;
    return float4(color, 1);
}
