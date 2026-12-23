//! # Tables with constant values, in functions and with more values than one WGSL array takes.
//! compute 1
//! hlsl 2021
//! reference d3d12
//! texture image: 2d 16x16 rgba8 = noise(1)
//! sampler nearest: point clamp
//! output result: uint[20] = 0
Texture2D image : register(t0);
SamplerState nearest : register(s0);
RWStructuredBuffer<uint> result : register(u0);

#define ROW(i) i, i * 3 + 1, i * 7 + 2, i ^ 21
#define ROWS_4(i) ROW(i), ROW(i + 1), ROW(i + 2), ROW(i + 3)
#define ROWS_16(i) ROWS_4(i), ROWS_4(i + 4), ROWS_4(i + 8), ROWS_4(i + 12)
#define ROWS_64(i) ROWS_16(i), ROWS_16(i + 16), ROWS_16(i + 32), ROWS_16(i + 48)
#define ROWS_256(i) ROWS_64(i), ROWS_64(i + 64), ROWS_64(i + 128), ROWS_64(i + 192)
static const uint large[2112] = { ROWS_256(0), ROWS_256(256), ROWS_16(512) };

uint in_function(uint i)
{
    static const uint table[6] = { 3, 1, 4, 1, 5, 9 };
    const uint2 pairs[2] = { { 5, 9 }, { 2, 6 } };
    uint changed[4] = { 3, 1, 4, 1 };
    changed[i & 3] += 10;
    return table[i % 6] + pairs[i & 1].y * 100 + changed[(i + 1) & 3] * 10000 + changed[i & 3] * 1000000;
}

[numthreads(1, 1, 1)]
void main(uint i : SV_DispatchThreadID)
{
    static const uint inside[64] = { ROWS_16(3) };
    for (uint k = 0; k < 4; k++)
    {
        result[k] = in_function(i + k);
        result[k + 4] = large[i + k * 690 + 23];
        result[k + 8] = large[large[i + k * 511] % 2112];
        result[k + 12] = inside[i + k * 21];
        uint sum = 0;
        [unroll]
        for (int pass = 0; pass < 3; pass++)
        {
            int own[5] = { pass, 5, 6, 7, pass };
            float4 texel = image.SampleLevel(nearest, float2(k + 0.5, 1.5) / 16, 0, int2(pass, 0));
            sum = sum * 256 + (uint)(texel.x * 255 + 0.5) * own[(i + k) * 4 % 5];
        }
        result[k + 16] = sum;
    }
}
