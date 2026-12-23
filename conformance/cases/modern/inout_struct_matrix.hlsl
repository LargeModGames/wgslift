//! pixel 4x4
// naga makes the matrix row_major, and DXC writes the element of an inout one in the wrong place.
struct S {
    float4x4 m;
    void set(float v) {
        m[1][3] = v;
    }
};
void row(inout S s, float4 v) {
    s.m[0] = v;
}
float4 main(float4 pos : SV_Position) : SV_Target {
    S s = (S)0;
    s.set(pos.x);
    row(s, pos);
    return s.m[0] + 2.0 * s.m[1] + 4.0 * s.m[3];
}
