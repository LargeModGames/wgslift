//! # The packed byte types of shader model 6.6.
//! reference d3d12
//! model 6_6
//! compute 4
//! buffer source: uint[64] = bits(11)
//! output result: uint4[64] = 0
//! output bytes: int4[64] = 0
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<uint4> result : register(u0);
RWStructuredBuffer<int4> bytes : register(u1);

uint8_t4_packed invert(uint8_t4_packed p) { return ~p; }

[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint bits = source[id.x];
    uint8_t4_packed p = bits;
    int8_t4_packed s = (int8_t4_packed)bits;
    uint4 u = unpack_u8u32(p);
    int4 i = unpack_s8s32(s);
    result[id.x] = uint4(pack_u8(u + 3), pack_clamp_u8(i * 2), uint(invert(p)), uint(s) >> 24);
    bytes[id.x] = i + int4(unpack_u8u32(pack_clamp_s8(i * 3)));
}
