//! # Tables with constant values, in functions and with more values than one WGSL array takes.
//! compute 1
//! hlsl 2021
//! reference d3d12
//! output result: uint[16] = 0
RWStructuredBuffer<uint> result : register(u0);

#define ROW(i) i, i * 3 + 1, i * 7 + 2, i ^ 21
#define ROWS_4(i) ROW(i), ROW(i + 1), ROW(i + 2), ROW(i + 3)
#define ROWS_16(i) ROWS_4(i), ROWS_4(i + 4), ROWS_4(i + 8), ROWS_4(i + 12)
#define ROWS_64(i) ROWS_16(i), ROWS_16(i + 16), ROWS_16(i + 32), ROWS_16(i + 48)
#define ROWS_256(i) ROWS_64(i), ROWS_64(i + 64), ROWS_64(i + 128), ROWS_64(i + 192)
static const uint large[2112] = { ROWS_256(0), ROWS_256(256), ROWS_16(512) };

uint in_function(uint i)
{
    static const uint table[4] = { 3, 1, 4, 1 };
    const uint2 pairs[2] = { { 5, 9 }, { 2, 6 } };
    uint changed[4] = { 3, 1, 4, 1 };
    changed[i & 3] += 10;
    return table[i & 3] + pairs[i & 1].y * 100 + changed[(i + 1) & 3] * 10000 + changed[i & 3] * 1000000;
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
    }
}
