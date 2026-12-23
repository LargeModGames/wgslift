//! # Buffers in structs and parameters, next to their global names.
//! compute 1
//! buffer source: uint[16] = random(4,0,1000)
//! output result: uint[32] = 0
//! output words: uint[16] = 0
StructuredBuffer<uint> source;
RWStructuredBuffer<uint> result;
RWByteAddressBuffer words;

struct Target { RWStructuredBuffer<uint> buffer; uint at; };
struct Reader { StructuredBuffer<uint> values; uint first; };

uint next(Reader r, uint i) { return r.values[r.first + i]; }

void add(RWStructuredBuffer<uint> b, uint i, uint value) { InterlockedAdd(b[i], value); }

uint read_then_store(RWStructuredBuffer<uint> b, uint i) { return b[i] * 10 + (result[i] = 7); }

void store(Target t, uint value) {
    t.buffer[t.at] = value;
    t.at++;
    t.buffer[t.at] = value + result[t.at - 1];
}

void words_of(RWByteAddressBuffer b, uint i) {
    uint old;
    b.InterlockedMax(i * 4, i + 3, old);
    b.Store(i * 4 + 32, old + b.Load(i * 4));
}

[numthreads(8, 1, 1)]
void main(uint i : SV_GroupIndex) {
    Reader r;
    r.values = source;
    r.first = 8;
    Target t;
    t.buffer = result;
    t.at = i * 2;
    store(t, next(r, i));
    add(result, 16 + i, next(r, i) + 1);
    add(t.buffer, 16 + i, 2);
    result[24 + i] = 5 + i;
    result[24 + i] = read_then_store(result, 24 + i);
    words_of(words, i);
}
