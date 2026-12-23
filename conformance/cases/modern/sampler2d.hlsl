//! # FXC still reads the Direct3D 9 samplers in shader model 5; DXC does not.
//! pixel 16x16
//! reference d3d11
//! fxc legacy
//! texture t: 2d 16x16 rgba32f mips=3 = noise(8)
//! sampler t: linear wrap
//! input TEXCOORD0: u(-1,1) v(-1,1)
//! tolerance abs=1e-5
sampler2D t;
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    return tex2Dlod(t, float4(p, 0, 0.5)) + 10 * tex2D(t, p * 1.5) + 100 * tex2Dgrad(t, p, 0.3, 0.2);
}
