//! # With `low` above `high` a constant below `low` gives `low`, and a value of the run
//! # time gives `high`.
//! pixel 4x4
//! input TEXCOORD0: u(-4,4) v(-4,4)
float4 main(float2 p : TEXCOORD0) : SV_Target {
    return float4(clamp(-1.0, 0.0, -1.5) + clamp(5.0, 3.0, 1.0), clamp(int(-1), int(0), int(-2)),
                  clamp(p.x, 3, 1), clamp(2.0, p.y + 8, 1));
}
