// Runs once: a noise texture for the gas, and the colours of glowing matter.
#include "common.hlsli"

RWTexture2D<float4> result : register(u0);

// Four random numbers, from "Hash functions for GPU rendering" by Jarzynski and Olano.
float4 random(uint4 v)
{
    v = v * 1664525u + 1013904223u;
    v += v.yzxy * v.wxyz;
    v ^= v >> 16;
    v += v.yzxy * v.wxyz;
    return (v >> 8) * exp2(-24);
}

// Four gradient noises at once. The grid repeats after `period` cells.
float4 noise(float2 p, uint period)
{
    int2 cell = (int2)floor(p);
    float2 f = p - cell;
    float4 corner[4];
    [unroll] for (uint i = 0; i < 4; i++)
    {
        int2 offset = int2(i & 1, i >> 1);
        float4 angle = Tau * random(uint4(uint2(cell + offset) & (period - 1), period, 7));
        float2 away = f - offset;
        corner[i] = cos(angle) * away.x + sin(angle) * away.y;
    }
    float2 s = f * f * f * (f * (f * 6 - 15) + 10);
    return lerp(lerp(corner[0], corner[1], s.x), lerp(corner[2], corner[3], s.x), s.y);
}

[numthreads(8, 8, 1)]
void Clouds(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float4 sum = 0;
    float height = 1;
    for (uint period = 4; period <= 128; period *= 2, height *= 0.55)
        sum += height * noise((id.xy + 0.5) / size * period, period);
    result[id.xy] = saturate(0.5 + 0.62 * sum);
}

// One lobe of the fits by Wyman, Sloan and Shirley to the CIE colour matching functions.
float lobe(float x, float mean, float below, float above)
{
    float t = (x - mean) * (x < mean ? below : above);
    return exp(-0.5 * t * t);
}

[numthreads(64, 1, 1)]
void Spectrum(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float kelvin = max((id.x + 0.5) / size.x * HottestSpectrum, 900);

    float3 xyz = 0;
    for (float nm = 380; nm < 780; nm += 5)
    {
        // Planck's law, relative to 560 nm to stay in the range of a float.
        float planck = pow(560 / nm, 5) * (exp(1.4388e7 / (560 * kelvin)) - 1) / (exp(1.4388e7 / (nm * kelvin)) - 1);
        xyz += planck * float3(
            1.056 * lobe(nm, 599.8, 0.0264, 0.0323) + 0.362 * lobe(nm, 442.0, 0.0624, 0.0374)
                - 0.065 * lobe(nm, 501.1, 0.0490, 0.0382),
            0.821 * lobe(nm, 568.8, 0.0213, 0.0247) + 0.286 * lobe(nm, 530.9, 0.0613, 0.0322),
            1.217 * lobe(nm, 437.0, 0.0845, 0.0278) + 0.681 * lobe(nm, 459.0, 0.0385, 0.0725));
    }
    static const float3x3 toRgb = { 3.2406, -1.5372, -0.4986,
                                   -0.9689,  1.8758,  0.0415,
                                    0.0557, -0.2040,  1.0570 };
    float3 rgb = max(mul(toRgb, xyz / xyz.y), 0);
    result[id.xy] = float4(rgb, 1);
}
