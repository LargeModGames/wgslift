// The Diligent Engine puts definitions with these names before every shader. This file was
// written for the corpus from how the shaders use them.
#define HLSL 1
#define D3D11 1
#define NDC_MIN_Z 0.0
#define F3NDC_XYZ_TO_UVD_SCALE float3(0.5, -0.5, 1.0)
#define MATRIX_ELEMENT(mat, row, col) mat[row][col]
#define VK_IMAGE_FORMAT(format)

float2x2 MatrixFromRows(float2 r0, float2 r1) { return float2x2(r0, r1); }
float3x3 MatrixFromRows(float3 r0, float3 r1, float3 r2) { return float3x3(r0, r1, r2); }
float4x4 MatrixFromRows(float4 r0, float4 r1, float4 r2, float4 r3) { return float4x4(r0, r1, r2, r3); }
float2 NormalizedDeviceXYToTexUV(float2 xy) { return float2(0.5, 0.5) + float2(0.5, -0.5) * xy; }
float2 TexUVToNormalizedDeviceXY(float2 uv) { return float2(2.0, -2.0) * uv + float2(-1.0, 1.0); }
float NormalizedDeviceZToDepth(float z) { return z; }
float DepthToNormalizedDeviceZ(float depth) { return depth; }

#define COMPARISON(name, op) \
    bool2 name(float2 a, float2 b) { return a op b; } \
    bool3 name(float3 a, float3 b) { return a op b; } \
    bool4 name(float4 a, float4 b) { return a op b; }
COMPARISON(Less, <)
COMPARISON(LessEqual, <=)
COMPARISON(Greater, >)
COMPARISON(GreaterEqual, >=)
COMPARISON(Equal, ==)
COMPARISON(NotEqual, !=)
#undef COMPARISON

bool2 Not(bool2 a) { return !a; }
bool3 Not(bool3 a) { return !a; }
bool4 Not(bool4 a) { return !a; }
