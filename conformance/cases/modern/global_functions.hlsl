//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// naga 30 does not fold these functions, so they cannot be in a WGSL `const`.
static const float2x2 M = transpose(float2x2(1, 2, 3, 4));
static const float D = determinant(float2x2(1, 2, 3, 5));
static const float L = lerp(1, 3, 0.5) + smoothstep(0, 1, 0.5);
static const float3 R = reflect(float3(1, 2, 3), float3(0, 1, 0));
static const float3 F = faceforward(float3(1, 2, 3), float3(0, 0, 1), float3(0, 0, 1));
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(M[0] + D, L + R.y, F.z) + p;
}
