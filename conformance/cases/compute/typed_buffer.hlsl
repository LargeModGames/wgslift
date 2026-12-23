//! compute 1
//! buffer source: float[64] = random(6,-4,4)
//! buffer ids: uint[64] = index(63,-1)
//! output result: float[64] = 0
Buffer<float> source;
Buffer<uint> ids;
RWBuffer<float> result;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    result[i] = source[ids[i]] * 2;
}
