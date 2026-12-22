// The surface for the eye: its height, and its age times the height. Smaller and smaller
// copies give the mean around a place, for the soft shadows in the gaps and the colour.
#include "common.hlsli"

Texture2D<float4>   colony : register(t0);
RWTexture2D<float2> relief : register(u0);

[numthreads(8, 8, 1)]
void Raise(uint3 id : SV_DispatchThreadID)
{
    float4 cell = colony[id.xy];
    // Round on top, with a foot that meets the floor.
    float body = smoothstep(0.06, 0.36, cell.y);
    float top = sqrt(body) * lerp(0.62, 1, saturate(cell.z));
    relief[id.xy] = float2(top, top * cell.z);
}

Texture2D<float2> source : register(t1);
SamplerState linearRepeat : register(s0);

float2 Blur(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float2 size;
    source.GetDimensions(size.x, size.y);
    float2 step = 0.75 / size;
    return 0.25 * (source.SampleLevel(linearRepeat, uv + step, 0)
                 + source.SampleLevel(linearRepeat, uv - step, 0)
                 + source.SampleLevel(linearRepeat, uv + step * float2(1, -1), 0)
                 + source.SampleLevel(linearRepeat, uv - step * float2(1, -1), 0));
}
