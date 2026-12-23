//! # Reads outside of a buffer give 0, and writes there do nothing.
//! compute 1
//! buffer source: float4[8] = random(1,-5,5)
//! buffer words: uint[6] = bits(2)
//! buffer numbers: int[8] = bits(3)
//! output result: float4[64] = 7
//! output raw: uint[16] = 1
//! output small: uint[8] = 3
StructuredBuffer<float4> source;
ByteAddressBuffer words;
StructuredBuffer<int> numbers;
RWStructuredBuffer<float4> result;
RWByteAddressBuffer raw;
RWStructuredBuffer<uint> small;
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float4 a = source[i] + source[i - 30].y;
    a.x += words.Load4(i * 4).x > 77 ? 1 : 2;
    result[i] = a;
    result[i + 32] = float4(numbers[i * 77777777], words.Load3(i * 4 + 4) >> 16);
    small[i] = i;
    raw.Store2(i * 8, uint2(i, 100 + i));
    if (i == 20) raw.Store4(56, uint4(5, 6, 7, 8));
}
