// The blur of a wide lens, and from light to the colours of a screen.
#include "common.hlsli"

Texture2D<float4> hdr    : register(t0);  // light, and how far out of focus it is
SamplerState linearClamp : register(s0);

float3 film(float3 x)
{
    return saturate(x * (1.9 * x + 0.05) / (x * (1.85 * x + 0.62) + 0.13));
}

float3 toScreen(float3 x)
{
    return select(x < 0.0031308, 12.92 * x, 1.055 * pow(x, 1 / 2.4) - 0.055);
}

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    static const int   Samples = 40;
    static const float Widest = 0.035;  // of the width of the picture
    float noise = frac(52.9829189 * frac(dot(position.xy, float2(0.06711056, 0.00583715))));

    float4 center = hdr.SampleLevel(linearClamp, uv, 0);
    float own = focus * center.a * Widest;
    float3 sum = center.rgb;
    float weights = 1;
    [loop] for (int i = 1; i < Samples; i++)
    {
        // A spiral with the golden angle fills the disc evenly.
        float radius = sqrt(i / (float)Samples) * max(own, 0.6 / resolution.x);
        float2 way;
        sincos(i * 2.3999632 + noise * 6.2831853, way.y, way.x);
        float4 there = hdr.SampleLevel(linearClamp, uv + way * radius * float2(1, resolution.x / resolution.y), 0);
        // A sharp place does not spread over its blurred background.
        float weight = saturate(focus * there.a * Widest / max(radius, 1e-5) + 0.05);
        sum += there.rgb * weight;
        weights += weight;
    }
    float3 color = sum / weights;
    float2 corner = uv - 0.5;
    color *= 1 - 1.1 * dot(corner, corner);
    return float4(toScreen(film(color)) + (noise - 0.5) / 255, 1);
}
