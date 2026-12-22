//! # The inner variable ends with the inner loop. FXC keeps it, with a warning.
//! pixel 16x16
//! reference d3d12
float4 main(float4 pos : SV_Position) : SV_Target {
    float sum = 0;
    for (int i = 0; i < 4; i++) {
        for (int i = 0; i < 2; ++i) sum += i * pos.y;
        sum += i;
    }
    return float4(sum, pos.xy, 0);
}
