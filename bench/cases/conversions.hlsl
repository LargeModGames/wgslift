//! # Conversions between numbers that fit
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-scalar
//! compute 1
//! buffer source: float[8] = -2.75 -1.5 -3.5 0 0.5 1.5 2.75 1000000
//! output result: int[64] = 0
StructuredBuffer<float> source : register(t0);
RWStructuredBuffer<int> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float f = source[id.x];
    uint at = id.x * 8;
    result[at] = (int)f;
    result[at + 1] = (int)(uint)abs(f);
    result[at + 2] = (bool)f;
    result[at + 3] = asint((float)(int)f);
    result[at + 4] = asint((float)(bool)f);
    result[at + 5] = asint((float)(0xfffffff0u + id.x));
    result[at + 6] = asint(f);
    result[at + 7] = (int)id.x - 4;
}
