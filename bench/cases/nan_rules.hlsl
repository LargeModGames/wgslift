//! # min and max give the operand that is not a NaN
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/min--sm4---asm-
//! compute 1
//! buffer source: float[4] = 0x7fc00000 2 -3 0.25
//! output result: float[16] = 0
//! tolerance ulp=0
StructuredBuffer<float> source : register(t0);
RWStructuredBuffer<float> result : register(u0);
[numthreads(4, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float v = source[id.x];
    uint at = id.x * 4;
    result[at] = min(v, 0.5);
    result[at + 1] = max(0.5, v);
    result[at + 2] = min(1.0, v);
    result[at + 3] = max(v, -1.0);
}
