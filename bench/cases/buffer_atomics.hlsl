//! # Interlocked functions on a writable buffer
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/interlockedcompareexchange
//! compute 1
//! output result: uint[6] = 0 0 4294967295 0 7 0
//! output old: uint[2] = 0
RWStructuredBuffer<uint> result : register(u0);
RWStructuredBuffer<uint> old : register(u1);
[numthreads(16, 1, 1)]
void main(uint i : SV_GroupIndex) {
    InterlockedAdd(result[0], i);
    InterlockedMax(result[1], i * 3);
    InterlockedMin(result[2], i + 5);
    InterlockedXor(result[3], 1u << i);
    if (i == 0) {
        uint before;
        InterlockedCompareExchange(result[4], 7, 42, before);
        old[0] = before;
        InterlockedExchange(result[5], 9, before);
        old[1] = before;
    }
}
