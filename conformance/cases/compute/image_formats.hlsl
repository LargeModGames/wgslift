//! # Writes to textures of each format and shape, also outside of the texture.
//! compute 2 2
//! image colors: 2d 16x16 rgba8 = solid(0,0,0,0)
//! image halves: 2d 16x16 rgba16f = noise(1)
//! image pairs: 2d 16x16 rg32f = noise(2)
//! image counts: 2d 16x16 r32u = solid(1,0,0,0)
//! image signed_: 2darray 8x8x3 rgba32i = solid(0,0,0,0)
//! image volume: 3d 8x8x4 rgba32f = gradient
//! image untouched: 2d 5x3 rgba32f = noise(3)
//! tolerance colors: abs=0.004
//! tolerance halves: rel=0.001
RWTexture2D<unorm float4> colors : register(u0);
RWTexture2D<float4> halves : register(u1);
RWTexture2D<float2> pairs : register(u2);
RWTexture2D<uint> counts : register(u3);
RWTexture2DArray<int4> signed_ : register(u4);
RWTexture3D<float4> volume : register(u5);
RWTexture2D<float4> untouched : register(u6);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float2 at = (float2(id.xy) + 0.5) / 16;
    colors[id.xy] = float4(at, at.x * at.y, 2);
    if ((id.x + id.y) % 2 == 0) halves[id.xy] = float4(at * 100, -at);
    pairs[id.yx] = float2(id.x, at.y);
    counts[id.xy + 4] = id.x * 100 + id.y;
    signed_[uint3(id.xy, id.x % 4)] = int4(id.x, -int(id.y), id.x - id.y, 1 << 30);
    if (id.y % 2 == 0) volume[uint3(id.x / 2, id.y / 2, id.x % 4)] = float4(id, 1);
    if (id.x > 100) untouched[id.xy] = 1;
}
