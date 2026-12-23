//! # SV_ClipDistance cuts the triangle.
//! pixel 32x32
//! entry ps
//! vertex vs 3
//! uniform planes: float4[2] = 1 0.25 0 0.3  -0.5 1 0 0.4
//! tolerance abs=1e-5 ulp=16
float4 planes[2];

float4 vs(uint id : SV_VertexID, out float2 clip : SV_ClipDistance) : SV_Position {
    float4 position = float4(id == 2 ? 3 : -1, id == 1 ? 3 : -1, 0.5, 1);
    clip = float2(dot(position, planes[0]), dot(position, planes[1]));
    return position;
}

float4 ps(float4 position : SV_Position) : SV_Target {
    return float4(position.xy, 1, 1);
}
