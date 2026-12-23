//! # Load, and SampleLevel with a linear filter
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-to-samplelevel
//! compute 1
//! texture image: 2d 8x8 rgba8 mips=2 = noise(21)
//! sampler smooth: linear clamp
//! output result: float4[48] = 0
//! tolerance abs=0.002
Texture2D<float4> image : register(t0);
SamplerState smooth : register(s0);
RWStructuredBuffer<float4> result : register(u0);
[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint width, height;
    image.GetDimensions(width, height);
    int2 at = int2(id.x % 4, id.x / 4);
    result[id.x * 3] = image.Load(int3(at, 0));
    result[id.x * 3 + 1] = image.SampleLevel(smooth, (at + 0.5) / float2(width, height), 0);
    result[id.x * 3 + 2] = image.SampleLevel(smooth, at / 3.0, 1);
}
