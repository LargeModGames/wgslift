//! # The classes of floats come from the bits: a comparison misses NaN on Vulkan.
//! pixel 32x4
//! fxc ieee
//! uniform a: uint4[8] = 0 0x80000000 0x3f800000 0xbf800000 0x3f000000 0xbf000000 0x3fc00000 0x40200000 0xc0200000 0x3effffff 0x3f800001 0x40400000 0x3a83126f 0xc0e80000 0x4b800000 0xcb800001 0x4f000000 0xcf000000 0x4f800000 0x7f7fffff 0xff7fffff 0x00800000 0x7f800000 0xff800000 0x7fc00000 0x41200000 0xc1200000 0x3dcccccd 0x42b10000 0xc2c80000 0x358637bd 0x43b40000
//! uniform one: float = 1
cbuffer Settings { uint4 a[8]; float one; };
// The product makes a float of the bits: without it the shader works on integers only.
float value(uint n, uint add) { return asfloat(a[n >> 2 & 7][n & 3] + add) * one; }
float4 main(float4 pos : SV_Position) : SV_Target {
    uint n = uint(pos.x);
    float x = value(n, uint(pos.y)), y = value(n * 7 + uint(pos.y), 0);
    float2x2 m = float2x2(x, 1, -x, y);
    return float4(isnan(x) + 2 * isnan(-x) + 4 * (isnan(x) || isnan(y)) + 8 * any(isnan(m)),
                  isinf(x) + 2 * isinf(x * 0.5) + 4 * (isinf(x) || isinf(y)) + 8 * any(isinf(m)),
                  isfinite(x) + 2 * (isfinite(x) && isfinite(y)) + 4 * all(isfinite(m)),
                  (isfinite(x) && x > y) + 2 * !all(isfinite(float2(x, y))));
}
