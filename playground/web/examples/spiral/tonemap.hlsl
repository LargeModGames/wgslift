// From light to the colours of a screen.
#include "common.hlsli"

Texture2D<float4> hdr   : register(t0);
Texture2D<float4> bloom : register(t1);

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float3 color = lerp(hdr.SampleLevel(linearClamp, uv, 0).rgb, bloom.SampleLevel(linearClamp, uv, 0).rgb, glow);
    color *= exposure;

    // A strong light looks white, whatever its colour is.
    float most = max(color.r, max(color.g, color.b));
    color = lerp(color, most, 0.5 * smoothstep(0.8, 8, most));
    color = 1 - exp(-1.6 * color);
    color = select(color < 0.0031308, 12.92 * color, 1.055 * pow(color, 1 / 2.4) - 0.055);

    float noise = frac(52.9829189 * frac(dot(position.xy, float2(0.06711056, 0.00583715))));
    return float4(color + (noise - 0.5) / 255, 1);
}
