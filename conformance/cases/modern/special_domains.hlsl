//! # Values outside the domain give NaN or infinity in the modern dialect.
//! pixel 8x1
//! input TEXCOORD0: u(-4,4) v(1,1)
//! uniform zero: float = 0
//! fxc ieee
//! dxc -Gis
cbuffer Settings { float zero; };
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {
    return float4(sqrt(p.x) >= 0, log(p.x) < 100, p.x / zero, zero / (zero * p.x) == 1);
}
