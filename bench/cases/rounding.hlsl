//! # round takes the even number at a half; trunc, floor, ceil and frac
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-round
//! compute 1
//! buffer source: float[8] = -2.5 -1.5 -0.5 0.5 1.5 2.5 3.25 -3.75
//! output result: float[40] = 0
//! tolerance ulp=0
StructuredBuffer<float> source : register(t0);
RWStructuredBuffer<float> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float v = source[id.x];
    uint at = id.x * 5;
    result[at] = round(v);
    result[at + 1] = trunc(v);
    result[at + 2] = floor(v);
    result[at + 3] = ceil(v);
    result[at + 4] = frac(v);
}
