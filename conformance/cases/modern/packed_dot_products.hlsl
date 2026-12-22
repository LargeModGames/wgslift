//! pixel 32x32
//! reference d3d12
//! model 6_4
//! uniform random: uint4[16] = bits(5)
cbuffer Settings { uint4 random[16]; };
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint4 r = random[p.x & 15] ^ (p.y * 0x9e3779b9);
    return float4(dot4add_u8packed(r.x, r.y, p.x), dot4add_i8packed(r.x, r.y, -int(p.y)),
                  dot4add_u8packed(r.z, 0xffffffff, 7), dot4add_i8packed(r.w, r.w, 0));
}
