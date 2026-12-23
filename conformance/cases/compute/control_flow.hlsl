//! compute 4
//! buffer source: uint[256] = random(15,0,200)
//! output steps: uint2[256] = 0
StructuredBuffer<uint> source;
RWStructuredBuffer<uint2> steps;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    uint n = source[i];
    uint count = 0;
    [loop] while (n > 1 && count < 150) {
        n = (n & 1) ? 3 * n + 1 : n / 2;
        count++;
        if (count == 100) break;
    }
    switch (n) {
        case 0: count += 1000; break;
        case 1: break;
        default: count += 2000; break;
    }
    steps[i] = uint2(n, count);
}
