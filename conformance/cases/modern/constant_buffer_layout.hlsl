//! # The packing rules of a cbuffer: no value crosses a 16-byte register.
//! pixel 8x8
//! uniform a: float = 1
//! uniform b: float3 = 2 3 4
//! uniform c: float2 = 5 6
//! uniform d: float3 = 7 8 9
//! uniform e: float[3] = 10 11 12
//! uniform f: float = 13
//! uniform s.x: float2 = 14 15
//! uniform s.y: int3 = 16 17 18
//! uniform g: bool = true
struct Pair { float2 x; int3 y; };
cbuffer Layout {
    float a;
    float3 b;
    float2 c;
    float3 d;
    float e[3];
    float f;
    Pair s;
    bool g;
};
float4 main(float4 pos : SV_Position) : SV_Target {
    int k = int(pos.x) % 3;
    return float4(a + b.z * 10 + c.y * 100, d.x + e[k] * 10 + f * 1000, s.x.y + s.y.z * 100, g ? pos.x : -1);
}
