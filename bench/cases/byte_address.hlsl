//! # Reads and writes at byte offsets
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sm5-object-byteaddressbuffer
//! compute 1
//! buffer source: uint[32] = bits(5)
//! output result: uint[32] = 0
ByteAddressBuffer source : register(t0);
RWByteAddressBuffer result : register(u0);
[numthreads(4, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint at = id.x * 32;
    uint4 four = source.Load4(at);
    uint3 three = source.Load3(at + 16);
    result.Store4(at, four.wzyx);
    result.Store3(at + 16, three + uint3(1, 2, 3));
    result.Store(at + 28, source.Load(at + 28) ^ id.x);
}
