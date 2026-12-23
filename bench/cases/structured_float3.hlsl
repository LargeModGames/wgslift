//! # A structured buffer has no padding after a float3
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sm5-object-structuredbuffer
//! compute 1
//! buffer source: {float3, float, float3, uint, float2}[16] = random(11,0,64)
//! output result: {float3, float, float3, uint, float2}[16] = 0
struct Item { float3 a; float b; float3 c; uint d; float2 e; };
StructuredBuffer<Item> source : register(t0);
RWStructuredBuffer<Item> result : register(u0);
[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    Item item = source[id.x];
    item.a = item.c.zyx;
    item.d += 1;
    result[id.x] = item;
}
