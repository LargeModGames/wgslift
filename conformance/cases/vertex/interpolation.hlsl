//! # The interpolation modifiers where w is not 1, and SV_Position in the pixel shader.
//! pixel 40x40 targets=2
//! entry ps
//! vertex vs 3
//! attribute POSITION0: float4[3] = -1 -1 0.1 1  -3 9 1 3  12 -4 1 4
//! attribute TEXCOORD0: float2[3] = 0 0  0 4  4 0
//! tolerance abs=2e-5 ulp=64
struct Varyings {
    float4 position : SV_Position;
    float2 smooth : TEXCOORD0;
    noperspective float2 flat : TEXCOORD1;
    nointerpolation float2 first : TEXCOORD2;
    centroid float2 middle : TEXCOORD3;
};

void vs(float4 position : POSITION, float2 uv : TEXCOORD0, out Varyings result) {
    result.position = position;
    result.smooth = uv;
    result.flat = uv;
    result.first = uv + 0.5;
    result.middle = uv * 2;
}

void ps(Varyings input, out float4 a : SV_Target0, out float4 b : SV_Target1) {
    a = float4(input.smooth, input.flat);
    b = float4(input.first.x, input.middle.y, input.position.x + input.position.y, input.position.w);
}
