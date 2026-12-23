//! # Sums of 64-bit numbers, with and without a carry. FXC crashes on this shader.
//! pixel 32x32
//! reference d3d12
//! uniform random: uint4[16] = bits(13)
cbuffer Settings { uint4 random[16]; };
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint4 a = random[p.x & 15], b = random[p.y & 15];
    if (p.x & 16) b.x = ~a.x + (p.y & 1);
    uint4 sums = AddUint64(a, b);
    uint2 sum = AddUint64(a.zy, b.xw);
    return float4(p.y & 16 ? sums >> 16 : sums & 0xffff) + float4(sum & 0xff, sum >> 24) / 256.0;
}
