//! # Values in a constant buffer do not cross a register of 16 bytes
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-packing-rules
//! compute 1
//! uniform a: float = 1
//! uniform b: float3 = 2 3 4
//! uniform c: float2 = 5 6
//! uniform d: float3 = 7 8 9
//! uniform e: float[3] = 10 11 12
//! uniform f: float4 = 13 14 0 0
//! uniform g: uint = 15
//! uniform s.x: float2 = 16 17
//! uniform s.y: int3 = 18 19 20
//! output result: float[20] = 0
struct Pair { float2 x; int3 y; };
cbuffer Values : register(b0) {
    float a;
    float3 b;
    float2 c;
    float3 d;
    float e[3];
    float4 f;
    uint g;
    Pair s;
};
RWStructuredBuffer<float> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    result[0] = a;
    result[1] = b.x; result[2] = b.y; result[3] = b.z;
    result[4] = c.x; result[5] = c.y;
    result[6] = d.x; result[7] = d.y; result[8] = d.z;
    for (uint i = 0; i < 3; i++) result[9 + i] = e[i];
    result[12] = f.x; result[13] = f.y;
    result[14] = g;
    result[15] = s.x.x; result[16] = s.x.y;
    result[17] = s.y.x; result[18] = s.y.y; result[19] = s.y.z;
}
