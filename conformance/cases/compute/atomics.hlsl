//! # Results that do not depend on the order of the threads.
//! compute 4
//! buffer source: uint[256] = bits(8)
//! output totals: uint[8] = 0 0 0xffffffff 0 0xffffffff 0 0 0
//! output bins: uint[16] = 0
StructuredBuffer<uint> source;
RWStructuredBuffer<uint> totals;
RWByteAddressBuffer bins;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    uint v = source[i];
    uint old;
    InterlockedAdd(totals[0], v);
    InterlockedMax(totals[1], v);
    InterlockedMin(totals[2], v);
    InterlockedOr(totals[3], v & 0x0f0f0f0f);
    InterlockedAnd(totals[4], v | 0x00ff00ff);
    InterlockedXor(totals[5], v);
    InterlockedCompareExchange(totals[6], 0, 77, old);
    bins.InterlockedAdd((v >> 28) * 4, 1, old);
}
