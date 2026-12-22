// A vertex shader: instances, a camera and normals.
// A matrix in a buffer is column_major by default.
cbuffer Camera : register(b0)
{
    float4x4 viewProjection;
    float3   eye;
};

struct Instance
{
    row_major float3x4 world;
    float4 color;
};

StructuredBuffer<Instance> instances : register(t0);

struct VertexInput
{
    float3 position : POSITION;
    float3 normal   : NORMAL;
    float2 uv       : TEXCOORD0;
    uint   instance : SV_InstanceID;
};

struct VertexOutput
{
    float4 position : SV_Position;
    float2 uv       : TEXCOORD0;
    float3 normal   : TEXCOORD1;
    float3 toEye    : TEXCOORD2;
    nointerpolation float4 color : COLOR0;
};

VertexOutput main(VertexInput input)
{
    Instance item = instances[input.instance];
    float3 world = mul(item.world, float4(input.position, 1));

    VertexOutput output;
    output.position = mul(viewProjection, float4(world, 1));
    output.uv = input.uv;
    output.normal = normalize(mul((float3x3)item.world, input.normal));
    output.toEye = eye - world;
    output.color = item.color;
    return output;
}
