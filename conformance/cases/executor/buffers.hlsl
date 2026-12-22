//! compute 2
//! wgsl buffers.wgsl
//! buffer source: {float3, float, uint, float2}[64] = random(1,-4,4)
//! buffer raw: uint[64] = bits(2)
//! output moved: {float3, float, uint, float2}[64] = 0
//! output words: uint[64] = 0
//! uniform scale: float = 0.5
//! uniform shift: int3 = 1 -2 3
//! uniform turn: float3x3 = 0 1 0 -1 0 0 0 0 1
//! uniform steps: float4[2] = 1 2 3 4 5 6 7 8
//! tolerance abs=1e-6
struct Item { float3 position; float mass; uint id; float2 speed; };
StructuredBuffer<Item> source;
ByteAddressBuffer raw;
RWStructuredBuffer<Item> moved;
RWByteAddressBuffer words;
cbuffer Settings { float scale; int3 shift; float3x3 turn; float4 steps[2]; };
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    Item item = source[i];
    item.position = mul(turn, item.position) * scale + shift;
    item.mass += steps[i & 1].z;
    item.id += i;
    item.speed = item.speed.yx;
    moved[i] = item;
    words.Store(i * 4, raw.Load(i * 4) ^ i);
}
