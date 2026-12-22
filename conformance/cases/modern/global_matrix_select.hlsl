//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A global constant can choose between two matrices.
static const int N = 3;
static const float2x2 M = N > 2 ? float2x2(1, 2, 3, 4) : float2x2(5, 6, 7, 8);
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return p + float4(M[0], M[1]);
}
