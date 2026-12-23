//! # Attributes that are shorter than the input, integers, and a matrix for each vertex.
//! pixel 32x32
//! entry ps
//! vertex vs 3
//! attribute POSITION0: float2[3] = -1 -1  -1 3  3 -1
//! attribute BLENDINDICES0: uint4[3] = 0 1 2 3  3 2 1 0  1 1 0 2
//! attribute BLENDWEIGHT0: float4[3] = 0.5 0.25 0.125 0.125
//! attribute SHIFT0: int[3] = -1 2 -3
//! attribute TRANSFORM0: float2[3] = 1 0  1 0  1 0
//! attribute TRANSFORM1: float2[3] = 0.1 1  0.2 1  0.3 1
//! attribute TRANSFORM2: float2[3] = 0 0.1  0 0.2  0 0.3
//! uniform bones: float4[4] = random(9,-1,1)
//! tolerance abs=1e-5 ulp=16
float4 bones[4];

struct Input {
    float4 position : POSITION;
    uint4 indices : BLENDINDICES;
    float4 weights : BLENDWEIGHT;
    int shift : SHIFT;
    float2x3 transform : TRANSFORM;
};

float4 vs(Input input, out float4 color : COLOR0) : SV_Position {
    color = 0;
    for (int i = 0; i < 4; i++) {
        color += bones[input.indices[i]] * input.weights[i];
    }
    color.w += input.shift;
    color.xy += mul(input.transform, float3(input.position.zw, 1));
    return input.position;
}

float4 ps(float4 position : SV_Position, float4 color : COLOR0) : SV_Target {
    return color;
}
