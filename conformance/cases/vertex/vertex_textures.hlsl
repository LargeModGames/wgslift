//! # Texture reads in the vertex shader, with one texture in both stages.
//! pixel 32x32
//! entry ps
//! vertex vs 24
//! texture heights: 2d 16x16 rgba32f mips=3 = noise(5)
//! texture table: 2d 4x4 rgba32f = noise(6)
//! sampler smooth: linear clamp
//! tolerance abs=1e-3
Texture2D<float4> heights;
Texture2D<float4> table;
SamplerState smooth;

struct Varyings { float4 position : SV_Position; float4 color : COLOR; float2 uv : TEXCOORD; };

Varyings vs(uint id : SV_VertexID) {
    static const float2 corners[6] = { {0, 0}, {0, 1}, {1, 1}, {1, 1}, {1, 0}, {0, 0} };
    uint2 cell = uint2(id / 6 % 2, id / 12);
    Varyings result;
    result.uv = (cell + corners[id % 6]) / 2;
    float height = heights.SampleLevel(smooth, result.uv, 0.5).x;
    uint width, rows;
    table.GetDimensions(width, rows);
    result.color = table.Load(int3(cell * width / 2, 0)) + height;
    result.position = float4(result.uv * 2 - 1, height, 1);
    return result;
}

float4 ps(Varyings input) : SV_Target {
    return input.color + heights.Sample(smooth, input.uv);
}
