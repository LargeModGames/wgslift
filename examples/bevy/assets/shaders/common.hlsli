// What the vertex shader of Bevy gives to a material.
struct Varying {
    float4 position : SV_Position;
    float4 world : WORLDPOS;
    float3 normal : NORMAL;
};
