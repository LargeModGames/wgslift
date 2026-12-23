//! # A draw without vertex buffers: the ids index a buffer, and integers go to the pixel shader.
//! pixel 48x32
//! entry ps
//! vertex vs 6 instances=4
//! buffer corners: float2[6] = -1 -1  -1 1  1 1  1 1  1 -1  -1 -1
//! buffer sprites: {float2, float2, uint}[4] = random(8,0.1,0.45)
//! uniform offsets: float4[4] = -0.5 -0.5 0 0  0.5 -0.5 0 0  -0.5 0.5 0 0  0.5 0.5 0 0
//! tolerance abs=1e-5 ulp=16
struct Sprite { float2 size; float2 tint; uint kind; };
StructuredBuffer<float2> corners;
StructuredBuffer<Sprite> sprites;
float4 offsets[4];

struct Varyings {
    nointerpolation uint kind : KIND;
    nointerpolation int2 ids : IDS;
    float2 corner : TEXCOORD0;
    float3 tint : TEXCOORD1;
    float4 position : SV_Position;
};

Varyings vs(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    Sprite sprite = sprites[instance];
    Varyings result;
    result.corner = corners[vertex];
    result.kind = instance * 10 + vertex / 3;
    result.ids = int2(vertex / 3, -int(instance));
    result.tint = float3(sprite.tint, vertex & 1);
    result.position = float4(result.corner * sprite.size + offsets[instance].xy, 0.5, 1);
    return result;
}

float4 ps(Varyings input) : SV_Target {
    float inside = dot(input.corner, input.corner) < 0.8;
    return float4(input.tint * inside, input.kind + 0.125 * input.ids.x) + input.ids.y;
}
