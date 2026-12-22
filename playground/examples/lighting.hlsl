// Direct3D 11: a normal map under a light at the pointer.
Texture2D albedoMap : register(t0);
Texture2D normalMap : register(t1);
SamplerState linearWrap : register(s0);

cbuffer Frame : register(b0)
{
    float2 resolution : packoffset(c0.x);
    float2 mouse      : packoffset(c0.z);
};

cbuffer Material : register(b1)
{
    float3 lightColor : packoffset(c0);
    float  gloss      : packoffset(c0.w);
    float  tiling     : packoffset(c1.x);
    float  ambient    : packoffset(c1.y);
};

struct PixelInput
{
    float4 position : SV_Position;
    float2 uv       : TEXCOORD0;
};

float4 main(PixelInput input) : SV_Target
{
    float2 aspect = float2(resolution.x / resolution.y, 1);
    float2 uv = input.uv * aspect * tiling * 4;

    float3 albedo = albedoMap.Sample(linearWrap, input.uv).rgb;
    float3 normal = normalize(normalMap.Sample(linearWrap, uv).xyz * 2 - 1);

    float3 toLight = float3((mouse - input.uv) * aspect, 0.3);
    float falloff = 0.3 / (0.2 + dot(toLight, toLight));
    toLight = normalize(toLight);

    float diffuse = saturate(dot(normal, toLight));
    float3 halfway = normalize(toLight + float3(0, 0, 1));
    float specular = pow(saturate(dot(normal, halfway)), exp2(gloss * 10)) * gloss;

    float3 lit = albedo * (ambient * 0.3 + diffuse * falloff * lightColor);
    return float4(lit + specular * falloff * lightColor, 1);
}
