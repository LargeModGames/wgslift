//! # The usual vertex shader: matrices in a constant buffer that both stages read.
//! pixel 64x64
//! entry pixel
//! vertex vertex 12
//! attribute POSITION0: float3[12] = -1 -1 0  -1 1 0  1 1 0   1 1 0  1 -1 0  -1 -1 0   -1 -1 0.5  0 1 1  1 -1 0.5   0 -1 -1  1 0 -1  -1 0.5 1
//! attribute NORMAL0: float3[12] = random(3,-1,1)
//! attribute TEXCOORD0: float2[12] = 0 1  0 0  1 0  1 0  1 1  0 1
//! attribute COLOR0: float4[12] = random(4,0,1)
//! uniform world: float4x4 = 0.6 -0.2 0.1 0.05  0.2 0.6 0 -0.1  0 0.3 0.7 0.2  0 0 0 1
//! uniform view_projection: float4x4 = 1.1 0 0 0  0 1.3 0 0  0 0 1.01 2.5  0 0 1 3
//! uniform normal_matrix: float3x3 = 0.9 -0.3 0  0.3 0.9 0.1  0 -0.1 1
//! uniform light: float3 = 0.3 0.8 -0.5
//! uniform gain: float = 0.75
//! tolerance abs=1e-5 ulp=16
cbuffer Camera : register(b0) {
    row_major float4x4 world;
    float4x4 view_projection;
    float3 light;
    float gain;
    float3x3 normal_matrix;
};

struct Input {
    float3 position : POSITION;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
    float4 color : COLOR0;
};

struct Varyings {
    float4 position : SV_Position;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
    float4 color : COLOR0;
    float depth : TEXCOORD3;
};

Varyings vertex(Input input) {
    Varyings result;
    float4 world_position = mul(world, float4(input.position, 1));
    result.position = mul(view_projection, world_position);
    result.normal = mul(normal_matrix, input.normal);
    result.uv = input.uv * 2 - 0.5;
    result.color = input.color;
    result.depth = result.position.z;
    return result;
}

float4 pixel(Varyings input) : SV_Target {
    float diffuse = saturate(dot(input.normal, light)) * gain + 0.25;
    return float4(input.color.rgb * diffuse + float3(frac(input.uv), input.depth), input.color.a);
}
