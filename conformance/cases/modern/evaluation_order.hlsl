//! # Arguments with side effects, inout and out parameters.
//! pixel 16x16
static float state = 1;
float step_state(float k) { state = state * 2 + k; return state; }
void swap(inout float a, inout float b) { float t = a; a = b; b = t; }
void split(float x, out float whole, out float part) { whole = floor(x); part = x - whole; }
float4 main(float4 pos : SV_Position) : SV_Target {
    float a = step_state(1) - step_state(pos.x);
    float b = pos.y;
    swap(a, b);
    float2 parts;
    split(pos.x * 0.25, parts.x, parts.y);
    return float4(a, b, parts);
}
