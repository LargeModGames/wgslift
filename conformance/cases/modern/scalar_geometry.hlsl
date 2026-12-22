//! # The functions on vectors take scalars.
//! pixel 32x32
//! fxc ieee
//! dxc -Gis
//! tolerance ulp=4 nan=equal
//! uniform a: uint4[8] = 0 0x80000000 0x3f800000 0xbf800000 0x3f000000 0xbf000000 0x3fc00000 0x40200000 0xc0200000 0x3effffff 0x3f800001 0x40400000 0x3a83126f 0xc0e80000 0x4b800000 0xcb800001 0x4f000000 0xcf000000 0x4f800000 0x7f7fffff 0xff7fffff 0x00800000 0x7f800000 0xff800000 0x7fc00000 0x41200000 0xc1200000 0x3dcccccd 0x42b10000 0xc2c80000 0x358637bd 0x43b40000
cbuffer Settings { uint4 a[8]; };
float value(float i) { uint n = uint(i); return asfloat(a[n >> 2][n & 3]); }
float4 main(float4 pos : SV_Position) : SV_Target {
    float x = value(pos.x), y = value(pos.y);
    // fxc and dxc disagree about a NaN in `faceforward`.
    float2 finite = clamp(float2(x, y), -1e10, 1e10);
    return float4(normalize(x), length(y) + distance(x, 1), reflect(finite.x, finite.y),
                  faceforward(x, finite.y, finite.x));
}
