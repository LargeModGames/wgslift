//! # A value after an array uses the rest of the last register
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-packing-rules
//! compute 1
//! uniform a: float[3] = 1 2 3
//! uniform b: float2 = 4 5
//! output result: float[5] = 0
cbuffer Values : register(b0) {
    float a[3];
    float2 b;
};
RWStructuredBuffer<float> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    for (uint i = 0; i < 3; i++) result[i] = a[i];
    result[3] = b.x;
    result[4] = b.y;
}
