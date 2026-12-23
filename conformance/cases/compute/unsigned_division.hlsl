//! # Division of unsigned integers by zero gives all ones.
//! compute 1
//! buffer a: uint[8] = 0 1 7 4294967295 2147483648 100 9 5
//! buffer b: uint[8] = 0 0 0 0 0 7 4294967295 1
//! output result: uint4[8] = 0
StructuredBuffer<uint> a;
StructuredBuffer<uint> b;
RWStructuredBuffer<uint4> result;
[numthreads(8, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    uint2 q = uint2(a[i], 50) / uint2(b[i], b[i]);
    result[i] = uint4(a[i] / b[i], a[i] % b[i], q);
}
