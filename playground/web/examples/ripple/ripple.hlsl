// Direct3D 9: waves around the pointer distort a picture.
sampler2D scene : register(s0);

float time;
float2 mouse;
float2 resolution;
float strength;
float3 tint;

float4 main(float2 uv : TEXCOORD0) : COLOR0
{
    float2 aspect = float2(resolution.x / resolution.y, 1);
    float2 away = (uv - mouse) * aspect;
    float dist = length(away);

    float wave = sin(dist * 50 - time * 5) * exp(-dist * 5);
    float2 offset = normalize(away) / aspect * wave * strength * 0.08;

    float4 color = tex2D(scene, uv + offset);
    color.rgb = pow(color.rgb * tint, 1.1) + saturate(wave) * strength * 0.5;
    return color;
}
