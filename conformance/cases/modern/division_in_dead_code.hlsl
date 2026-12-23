//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// The division never runs, so its divisor does not matter.
static const int N = 0;
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    int n = N;
    if (n == 0) {
        return p;
    }
    return 8 / n;
}
