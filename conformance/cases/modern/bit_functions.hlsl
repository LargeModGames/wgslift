//! # Every number of leading and trailing zeros and ones, 0 and -1.
//! pixel 64x33
//! uniform random: uint4[16] = bits(7)
cbuffer Settings { uint4 random[16]; };
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint x = p.y == 32 ? 0 : (random[p.x >> 2][p.x & 3] | 0x80000000) >> p.y;
    x = p.x < 32 ? x : ~x << (p.x - 32);
    // `& 63` keeps the result for "no bit", 0xffffffff, apart from the others.
    return float4(countbits(x) * 64 + (firstbitlow(x) & 63),
                  (firstbithigh(x) & 63) * 64 + (firstbithigh(int(x)) & 63),
                  reversebits(x) >> 16, reversebits(x) & 0xffff);
}
