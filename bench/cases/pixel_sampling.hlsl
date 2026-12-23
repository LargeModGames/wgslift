//! # Sample with mip levels in a pixel shader, and the position of the pixel
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-to-sample
//! pixel 16x16
//! texture image: 2d 16x16 rgba8 mips=3 = noise(31)
//! sampler smooth: linear wrap
//! tolerance abs=0.004
Texture2D<float4> image : register(t0);
SamplerState smooth : register(s0);
float4 main(float4 at : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float4 color = image.Sample(smooth, uv * 2);
    color += image.SampleBias(smooth, uv, 1);
    if (at.x > 8) color = image.SampleGrad(smooth, uv, float2(0.1, 0), float2(0, 0.1));
    return color + float4(floor(at.xy) / 64, 0, 0);
}
