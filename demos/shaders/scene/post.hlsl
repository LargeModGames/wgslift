#include "common.hlsli"

cbuffer Post : register(b4)
{
    float2 g_step;          // the blur direction, in texels
    float  g_threshold;
    float  g_exposure;
    uint   g_selected;
    float  g_weights[5];
};

Texture2D       g_source      : register(t0);
Texture2D       g_bloom       : register(t1);
Texture2D<uint> g_ids         : register(t2);
SamplerState    g_linearClamp : register(s0);

struct Varyings
{
    float4 position : SV_Position;
    float2 uv       : TEXCOORD0;
};

Varyings vsPost(uint vertex : SV_VertexID)
{
    Varyings output;
    output.position = fullscreenTriangle(vertex, 0);
    output.uv = output.position.xy * float2(0.5, -0.5) + 0.5;
    return output;
}

float2 texelSize(Texture2D image)
{
    float2 size;
    image.GetDimensions(size.x, size.y);
    return 1 / size;
}

// The bright parts at a quarter of the size: each sample is the mean of 2x2 texels.
float4 psDownsample(Varyings input) : SV_Target
{
    float2 texel = texelSize(g_source);
    float3 color = 0;
    for (int i = 0; i < 4; i++)
        color += g_source.Sample(g_linearClamp, input.uv + (float2(i & 1, i >> 1) * 2 - 1) * texel).rgb / 4;
    float bright = max(luminance(color) - g_threshold, 0);
    return float4(color * bright / (bright + 1), 1);
}

float4 psBlur(Varyings input) : SV_Target
{
    float2 step = g_step * texelSize(g_source);
    float3 color = g_source.Sample(g_linearClamp, input.uv).rgb * g_weights[0];
    for (int i = 1; i < 5; i++)
    {
        color += g_source.Sample(g_linearClamp, input.uv + i * step).rgb * g_weights[i];
        color += g_source.Sample(g_linearClamp, input.uv - i * step).rgb * g_weights[i];
    }
    return float4(color, 1);
}

float3 toneMap(float3 color)
{
    const float white = 6;
    float l = luminance(color);
    float mapped = l * (1 + l / (white * white)) / (1 + l);
    return saturate(color * mapped / max(l, 1e-5));
}

float3 toSrgb(float3 color)
{
    return color <= 0.0031308 ? color * 12.92 : 1.055 * pow(color, 1 / 2.4) - 0.055;
}

float4 psToneMap(Varyings input) : SV_Target
{
    int2 pixel = input.position.xy;
    float3 color = g_source[pixel].rgb + g_bloom.Sample(g_linearClamp, input.uv).rgb;
    color = toSrgb(toneMap(color * g_exposure));

    // An outline around the selected object.
    bool inside = g_ids[pixel] == g_selected;
    bool edge = false;
    [loop] for (int i = 0; i < 4; i++)
    {
        int2 offset = (i < 2 ? int2(1, 0) : int2(0, 1)) * (i % 2 ? 2 : -2);
        if ((g_ids.Load(int3(pixel + offset, 0)) == g_selected) != inside)
            edge = true;
    }
    if (g_selected != 0 && edge)
        color = float3(1, 0.6, 0.1);
    return float4(color, 1);
}
