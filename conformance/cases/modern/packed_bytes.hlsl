//! pixel 32x32
//! reference d3d12
//! model 6_6
//! uniform random: uint4[16] = bits(3)
cbuffer Settings { uint4 random[16]; };
uint4 random_at(uint2 p) { return random[(p.x + p.y * 3) & 15] ^ (p.y * 0x01030507); }
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint4 r = random_at(p);
    // Numbers on both sides of the ranges of the bytes.
    int4 x = int4(r) >> (p.x & 1 ? 22 : 24);
    uint4 bytes = unpack_u8u32(r.x) * 256 + unpack_u8u16(pack_u8(x));
    int4 signs = unpack_s8s32(r.y) * 256 + unpack_s8s16(pack_s8(x));
    uint4 low = unpack_u8u32(pack_clamp_u8(x));
    int4 high = unpack_s8s32(pack_clamp_s8(x));
    if ((p.y & 3) == 2) {
        return float4(pack_u8(x) & 0xffff, pack_clamp_u8(x) >> 8, pack_s8(x) % 1000, pack_clamp_s8(x) & 0xffff);
    }
    return p.y & 1 ? float4(bytes) + float4(signs) / 131072.0 : float4(low) * 1024 + float4(high);
}
