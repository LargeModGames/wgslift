//! # Undefined in the HLSL specification. The Direct3D instructions clamp to the limits
//! # of the integer and give 0 for NaN; WGSL clamps to the nearest float in the range.
//! compute 1
//! buffer source: float[32] = special
//! output result: int2[32] = 0
StructuredBuffer<float> source;
RWStructuredBuffer<int2> result;
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    result[i] = int2((int)source[i], (int)(uint)source[i]);
}
