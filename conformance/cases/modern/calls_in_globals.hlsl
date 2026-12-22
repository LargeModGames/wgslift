//! # The calls in the value of a global run from left to right, and each operand has the
//! # value from before the calls after it.
//! pixel 4x4
//! input TEXCOORD0: u(-4,4) v(-4,4)
static float k = 1;
float next(float by = 1) { return k += by; }
static float a = max(next(), next());
static float4 b = next() * 10 + next() * next();
static float c[3] = { k + next(), pow(next(), 3), next(next()) };
float4 main(float2 p : TEXCOORD0) : SV_Target {
    static float d = k * next();
    return float4(a + 100 * b.w, c[0] + c[1], c[2] + p.x, d + k);
}
