//! # Structs with matrices, arrays, bools and nested structs in structured buffers.
//! compute 1
//! buffer source: {float4, float4, float4, float3, uint, float3, uint, float4, int3, uint, float3}[8] = random(3,-9,9)
//! output result: {float4, float4, float4, float3, uint, float3, uint, float4, int3, uint, float3}[8] = 0
//! output parts: float4[8] = 0
struct Inner { float3 a; bool b; };
struct Item { float2x3 m; row_major float3x2 r; Inner in_[2]; float4 v; int3 i; uint u; float s[3]; };
StructuredBuffer<Item> source;
RWStructuredBuffer<Item> result;
RWStructuredBuffer<float4> parts;
[numthreads(8, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    Item it = source[i];
    it.m = it.m * 2;
    it.in_[1].a.y = it.s[i % 3];
    it.in_[0].b = false; it.in_[1].b = i > 99;
    result[i] = it;
    result[i].m[1] = source[i].m[0];
    result[i].m[0][i % 3] = 7;
    result[i].r[i % 3] = float2(i, 5);
    result[i].in_[1].a.xz *= 2;
    result[i].s[i % 3] = result[i].i[i % 3];
    parts[i] = float4(source[i].r._m21, source[i].m[i % 2][i % 3], source[i].in_[1].b ? 3 : source[i].in_[i % 2].a.y, source[i].r[i % 3].y);
}
