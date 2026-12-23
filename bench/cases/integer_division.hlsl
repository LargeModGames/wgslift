//! # Division and remainder of integers that are not zero
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-operators
//! compute 1
//! buffer a: int[8] = 7 -7 100 -100 2147483647 1 0 -12345
//! buffer b: int[8] = 2 -2 7 -7 10 3 5 -99
//! output result: int[32] = 0
StructuredBuffer<int> a : register(t0);
StructuredBuffer<int> b : register(t1);
RWStructuredBuffer<int> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint at = id.x * 4;
    result[at] = a[id.x] / b[id.x];
    result[at + 1] = a[id.x] % b[id.x];
    result[at + 2] = (uint)a[id.x] / (uint)abs(b[id.x]);
    result[at + 3] = (uint)a[id.x] % (uint)abs(b[id.x]);
}
