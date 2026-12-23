//! # Implicit mip levels with a bias.
//! pixel 16x16
//! texture color: 2d 64x64 rgba32f mips=7 = noise(9)
//! sampler soft: linear wrap
//! input TEXCOORD0: u(0,1) v(0,1)
//! tolerance abs=4e-2
Texture2D<float4> color;
SamplerState soft;
float4 main(float2 p : TEXCOORD0) : SV_Target { return color.SampleBias(soft, p, 1.5) + color.SampleBias(soft, p, -0.5, int2(1, -1)); }
