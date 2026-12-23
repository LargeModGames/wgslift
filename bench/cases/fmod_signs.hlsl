//! # The result of fmod has the sign of the first operand
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-fmod
//! compute 1
//! buffer a: float[8] = 5.5 -5.5 5.5 -5.5 0.75 -0.75 100.25 -7
//! buffer b: float[8] = 2 2 -2 -2 1 1 0.5 3
//! output result: float[16] = 0
//! tolerance abs=1e-5
StructuredBuffer<float> a : register(t0);
StructuredBuffer<float> b : register(t1);
RWStructuredBuffer<float> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    result[id.x * 2] = fmod(a[id.x], b[id.x]);
    result[id.x * 2 + 1] = abs(a[id.x]) % abs(b[id.x]);
}
