// Runs once: noise for the clouds and the foam. It repeats at its edges.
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
        float4 angle = 6.28318531 * random(uint4(uint2(cell + offset) & (period - 1), period, 3));
        float2 away = f - offset;
        corner[i] = cos(angle) * away.x + sin(angle) * away.y;
    }
    float2 s = f * f * f * (f * (f * 6 - 15) + 10);
    return lerp(lerp(corner[0], corner[1], s.x), lerp(corner[2], corner[3], s.x), s.y);
}

[numthreads(8, 8, 1)]
void Noise(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float4 sum = 0;
    float height = 1;
    for (uint period = 4; period <= 128; period *= 2, height *= 0.52)
        sum += height * noise((id.xy + 0.5) / size * period, period);
    result[id.xy] = saturate(0.5 + 0.6 * sum);
}
