//! # Reads of a texture that the same shader writes, with their order kept by a barrier.
//! compute 2 2
//! image heights: 2d 16x16 r32f = noise(4)
//! image marks: 2d 16x16 r32u = solid(0,0,0,0)
//! output result: float4[256] = 0
//! output sizes: uint2[4] = 0
RWTexture2D<float> heights : register(u0);
RWTexture2D<uint> marks : register(u1);
RWStructuredBuffer<float4> result : register(u2);
RWStructuredBuffer<uint2> sizes : register(u3);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint3 thread : SV_GroupThreadID, uint3 group : SV_GroupID) {
    float before = heights[id.xy];
    heights[id.xy] += 1;
    marks[id.xy] = marks[id.xy] * 2 + id.x;
    AllMemoryBarrierWithGroupSync();
    uint2 next = group.xy * 8 + (thread.xy + uint2(1, 3)) % 8;
    result[id.y * 16 + id.x] = float4(before, heights[next], marks[next], heights[id.xy + 1000]);
    uint width, height;
    heights.GetDimensions(width, height);
    sizes[group.y * 2 + group.x] = uint2(width, height);
}
