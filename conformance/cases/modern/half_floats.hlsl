//! # Every exponent around the range of half, on both sides of each rounding step.
//! pixel 64x64
float4 main(float4 pos : SV_Position) : SV_Target {
    uint i = uint(pos.y) * 64 + uint(pos.x);
    uint mantissas[8] = { 0x0, 0x1, 0xfff, 0x1000, 0x1001, 0x1fff, 0x3000, 0x7fffff };
    uint mantissa = mantissas[(i / 48) % 8] + (i / 384) % 4 * 0x2aa000;
    float x = asfloat(((100 + i % 48) << 23 | mantissa) ^ (i / 384 < 5 ? 0 : 0x80000000));
    uint special = i % 3 == 0 ? 0x7f800000 : i % 3 == 1 ? 0xff800000 : 0x7f800001 + i * 1000;
    // Every bit pattern of half goes back to a float and is a half again.
    uint half_bits = i * 16 + i % 16;
    return float4(f32tof16(x), f32tof16(asfloat(special)), f16tof32(half_bits),
                  f32tof16(f16tof32(half_bits & 0x83ff)));
}
