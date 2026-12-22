//! # Conversions of values in the range of the integer, and of any value to a half.
//! compute 1
//! buffer source: float[32] = special
//! output result: int3[32] = 0
//! output halves: float[32] = 0
//! tolerance ulp=0 nan=equal
StructuredBuffer<float> source;
RWStructuredBuffer<int3> result;
RWStructuredBuffer<float> halves;
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float x = source[i];
    float a = clamp(x, -2147483648.0, 2147483520.0);
    float b = clamp(x, 0.0, 4294967040.0);
    result[i] = int3((int)a, (int)(uint)b, f32tof16(x));
    halves[i] = f16tof32(f32tof16(x));
}
