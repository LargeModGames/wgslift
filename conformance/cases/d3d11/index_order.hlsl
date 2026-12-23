//! # FXC runs the last index first, except for a texel.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer start: uint[1] = 1
//! output rows: uint4[4] = 10 11 12 13 20 21 22 23 30 31 32 33 40 41 42 43
//! output written: uint4[4] = 0
//! output result: uint[16] = 0
//! texture image: 2d 16x16 rgba8 mips=3 = noise(1)
StructuredBuffer<uint> start : register(t0);
Texture2D<float4> image : register(t1);
RWStructuredBuffer<uint4> rows : register(u0);
RWStructuredBuffer<uint4> written : register(u1);
RWStructuredBuffer<uint> result : register(u2);

static uint calls = 0;
uint add(uint n) { calls += n; return calls; }

[numthreads(1, 1, 1)]
void main()
{
    uint4 vectors[4] = { rows[0], rows[1], rows[2], rows[3] };
    uint4x4 m = uint4x4(rows[0], rows[1], rows[2], rows[3]);
    uint table[4][4];
    for (uint k = 0; k < 16; k++) table[k / 4][k % 4] = k;

    uint i = start[0];
    result[0] = rows[i][i++];
    i = start[0];
    result[1] = rows[i++][i];
    i = start[0];
    result[2] = vectors[i][i++];
    i = start[0];
    result[3] = m[i][i++];
    i = start[0];
    result[4] = table[i][i++];
    i = start[0];
    result[5] = asuint(image[uint2(i, 0)][i++]);
    i = start[0];
    result[6] = asuint(image.mips[i][uint2(i++, 0)].x);

    i = start[0];
    written[i][i++] = 7;
    i = start[0];
    table[i][i++] = 9;
    result[7] = table[1][1];
    result[8] = table[2][1];

    uint2 c = uint2(start[0], 0);
    result[9] = rows[c.x][++c.y];
    i = start[0];
    result[10] = m[i][++i];
    result[11] = rows[add(1)][add(2)];
    calls = 0;
    result[12] = (rows[0] * add(1))[add(2)];
    c = uint2(5, start[0] - 1);
    result[13] = c.yx[c.y++];
}
