//! # A file for the effect framework of Direct3D 11: states, techniques and annotations.
//! pixel 16x16
//! hlsl 2018
//! reference d3d11
//! uniform gain: float = 1.5
//! uniform tint: float3 = 0.25 0.5 1
//! texture picture: 2d 16x16 rgba32f = noise(4)
//! sampler linearClamp: linear clamp
//! input TEXCOORD0: u(0,1) v(0,1)
Texture2D<float4> picture < string UIName = "Picture"; >;
SamplerState linearClamp
{
    Filter = MIN_MAG_MIP_LINEAR;
    AddressU = Clamp;
    AddressV = Clamp;
};
BlendState opaque { BlendEnable[0] = FALSE; };
DepthStencilState noDepth { DepthEnable = FALSE; DepthWriteMask = ZERO; };
RasterizerState solid { CullMode = NONE; };

cbuffer Look
{
    float gain < string UIWidget = "slider"; float UIMin = 0; > = 1;
    float3 tint : COLOR;
};

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float4 color = picture.Sample(linearClamp, uv);
    return float4(color.rgb * tint * gain, color.a);
}

technique11 Draw < bool shown = true; >
{
    pass First
    {
        SetPixelShader(CompileShader(ps_5_0, main()));
        SetBlendState(opaque, float4(0, 0, 0, 0), 0xffffffff);
        SetDepthStencilState(noDepth, 0);
        SetRasterizerState(solid);
    }
}
