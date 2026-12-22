cbuffer Frame : register(b0) {
    float2 texel;
    float strength;
};

struct Varying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};
