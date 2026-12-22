//! # DXC writes the `out` matrices transposed, and crashes on `sincos`.
//! pixel 32x32
//! reference d3d11
//! input TEXCOORD0: u(-2,2) v(-2,2)
//! tolerance ulp=16 abs=1e-6
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    float2x3 m = float2x3(p, 0.7, p.yx * 3, -1.2);
    float2x3 s, c, whole, exponent;
    sincos(m, s, c);
    float2x3 part = modf(m, whole);
    float2x3 mantissa = frexp(m, exponent);
    float2x3 r = s * 0.5 + c + part * 3 + whole + mantissa * 7 + exponent;
    float short_whole;
    float2 cut = modf(p.xyy, r[0].xy);
    return float4(r[0] + r[1], determinant(m) + cut.x + cut.y);
}
