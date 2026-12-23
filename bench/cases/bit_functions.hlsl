//! # countbits, reversebits and the first bits, also of zero
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/firstbit--sm5---asm-
//! compute 1
//! buffer source: uint[8] = 0 1 2 255 65536 2147483648 4294967295 4042322160
//! output result: uint[40] = 0
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<uint> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint v = source[id.x];
    uint at = id.x * 5;
    result[at] = countbits(v);
    result[at + 1] = reversebits(v);
    result[at + 2] = firstbitlow(v);
    result[at + 3] = firstbithigh(v);
    result[at + 4] = firstbithigh(asint(v));
}
