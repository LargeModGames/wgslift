//! # Signed and unsigned 32-bit operations, with the results as floats.
//! pixel 32x32
//! uniform k: int = -7
//! uniform m: uint = 3000000000
cbuffer Settings { int k; uint m; };
float4 main(float4 pos : SV_Position) : SV_Target {
    int2 i = int2(pos.xy) - 16;
    uint2 u = uint2(pos.xy);
    int a = i.x * k + (i.y << 3) - (i.x >> 1);
    uint b = (m >> u.x) ^ (m << u.y);
    int c = i.x / 5 + i.y % 5;
    uint d = (m / (u.x + 1)) % (u.y + 7) + (~u.x & 0xff) + (u.x | u.y);
    return float4(a, b & 0xffff, c, d);
}
