//! # Functions give the buffers that the shader reads and writes.
//! compute 1
//! hlsl 2021
//! reference d3d12
//! output words: uint[8] = 10 20 30 40 50 60 70 80
//! output items: uint[8] = 1 2 3 4 5 6 7 8
//! output result: uint[16] = 0
RWByteAddressBuffer words : register(u0);
RWStructuredBuffer<uint> items : register(u1);
RWStructuredBuffer<uint> result : register(u2);

struct Pair { RWByteAddressBuffer raw; uint at; };

RWByteAddressBuffer raw() { return words; }
RWStructuredBuffer<uint> list() { return items; }
RWStructuredBuffer<uint> same(RWStructuredBuffer<uint> b) { return b; }
Pair pair(uint at) { Pair p; p.raw = words; p.at = at; return p; }

uint bump(out uint old) { raw().InterlockedAdd(0, 5, old); return 0; }
uint add(RWStructuredBuffer<uint> b, out uint old) { old = b[0]; b[0] = old + 5; return 0; }
uint push(RWStructuredBuffer<uint> b) { b[1] += 1; return b[1]; }

[numthreads(1, 1, 1)]
void main(uint i : SV_DispatchThreadID)
{
    uint old;
    // The read comes before the call that writes.
    result[0] = words.Load(0) + bump(old);
    result[1] = old;
    result[2] = items[0] + add(list(), old);
    result[3] = old;

    raw().Store(4, 21);
    pair(8).raw.Store(8, 31);
    list()[2] = 33;
    list()[3] += list()[2];
    InterlockedMax(list()[4], 55, old);
    result[4] = old;

    // Only one side of the choice runs.
    bool never = i > 100;
    result[5] = never ? push(list()) : 9;
    result[6] = never ? list()[5]++ : 9;
    result[7] = never && (list()[6] = 50) > 0;
    result[8] = never || (list()[7] = 88) > 0;

    const uint two = 2;
    (two == 2 ? items : result)[5] = 61;
    InterlockedAdd((two > 2 ? result : items)[6], 1, old);
    result[9] = same(items)[5] + same(list())[6] + old;
}
