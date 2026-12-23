//! # 16-bit types need `-enable-16bit-types`.
//! pixel 64x32
//! reference d3d12
//! model 6_2
//! dxc -enable-16bit-types
//! uniform random: uint4[16] = bits(17)
cbuffer Settings { uint4 random[16]; };
float4 main(float4 pos : SV_Position) : SV_Target {
    uint2 p = uint2(pos.xy);
    uint r = random[p.x & 15][p.x >> 4] ^ (p.y * 0x0531);
    // An exponent below 31: no infinity and no NaN.
    uint16_t bits = uint16_t(r & 0xbbff);
    float16_t x = asfloat16(bits);
    return float4(x, asuint16(x), asint16(x), asint16(uint16_t2(r >> 16, r)).x);
}
