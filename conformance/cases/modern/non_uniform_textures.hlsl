//! # The index of a texture changes inside a quad. The mip level comes from the position.
//! pixel 16x16
//! texture layers[0]: 2d 64x64 rgba32f mips=7 = noise(9)
//! texture layers[1]: 2d 32x32 rgba32f mips=6 = noise(4)
//! texture layers[2]: 2d 128x64 rgba32f mips=8 = noise(5)
//! sampler soft: linear wrap
//! input TEXCOORD0: u(0,1.5) v(0,1)
//! reference d3d12
//! tolerance abs=4e-2
Texture2D<float4> layers[3] : register(t0);
SamplerState soft;
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    uint i = (uint(pos.x) + uint(pos.y) * 2) % 3;
    float4 plain = layers[NonUniformResourceIndex(i)].Sample(soft, p);
    return plain + layers[NonUniformResourceIndex(2 - i)].SampleBias(soft, p, 1.5, int2(1, -1));
}
