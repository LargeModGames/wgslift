// From light to the colours of a screen.
#include "common.hlsli"

Texture2D<float4> hdr    : register(t0);
Texture2D<float4> bloom  : register(t1);
SamplerState linearClamp : register(s0);

// Dark parts stay dark, and bright ones go slowly to white.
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
    float3 color = lerp(hdr.SampleLevel(linearClamp, uv, 0).rgb, bloom.SampleLevel(linearClamp, uv, 0).rgb, glow);
    float2 corner = uv - 0.5;
    color *= exposure * (1 - 0.9 * dot(corner, corner));
    // A strong light looks white, whatever its colour is.
    float grey = dot(color, float3(0.2126, 0.7152, 0.0722));
    color = max(0, lerp(grey, color, lerp(1.18, 0.35, smoothstep(0.7, 9, grey))));
    color = toScreen(lerp(film(color), min(1, color * film(grey) / max(grey, 1e-5)), 0.4));

    // Noise of less than one step of 8 bits hides the steps in the dark sky.
    float noise = frac(52.9829189 * frac(dot(position.xy, float2(0.06711056, 0.00583715))));
    return float4(color + (noise - 0.5) / 255, 1);
}
