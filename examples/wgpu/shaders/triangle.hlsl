cbuffer Frame : register(b0) {
    float4x4 transform;
    float3 tint;
    float brightness;
};

Texture2D<float4> image : register(t0);
SamplerState nearest : register(s0);

struct Varying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Varying vs(float3 position : POSITION, float2 uv : TEXCOORD0) {
    Varying v;
    v.position = mul(transform, float4(position, 1));
    v.uv = uv;
    return v;
}

float4 ps(Varying v) : SV_Target {
    return float4(image.Sample(nearest, v.uv).rgb * tint * brightness, 1);
}
