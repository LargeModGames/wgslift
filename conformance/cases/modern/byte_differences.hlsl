//! # `msad4` skips the bytes of the reference that are 0.
//! pixel 32x32
//! uniform random: uint4[16] = bits(11)
cbuffer Settings { uint4 random[16]; };
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint4 r = random[p.x & 15] ^ (p.y * 0x9e3779b9);
    uint skipped = 0xffu << (p.x & 31);
    return float4(msad4(r.x & ~skipped, r.yz, uint4(p, r.w & 255, 0)));
}
