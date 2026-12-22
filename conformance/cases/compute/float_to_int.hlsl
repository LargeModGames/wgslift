//! # Conversions of values out of range: Direct3D clamps them and gives 0 for NaN.
//! compute 1
//! buffer source: float[32] = special
//! output result: int4[32] = 0
StructuredBuffer<float> source;
RWStructuredBuffer<int4> result;
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float x = source[i];
    result[i] = int4((int)x, (int)(uint)x, f32tof16(x), asint(f16tof32(f32tof16(x))));
}
