//! # The overload that FXC takes for arguments of other types.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer source: float[4] = 1.5 -2.5 3 0
//! output result: float[16] = 0
StructuredBuffer<float> source : register(t0);
RWStructuredBuffer<float> result : register(u0);

float kind(float v) { return 1; }
float kind(int v) { return 2; }
float kind(uint v) { return 3; }
float kind(float2 v) { return 4; }
float kind(float3 v) { return 5; }
float kind(float4 v) { return 6; }

float size(float v) { return 1; }
float size(float3 v) { return 3; }
float narrow(half v) { return 1; }
float narrow(double v) { return 2; }
float signs(int v) { return v < 0 ? -1 : 1; }
float parts(float2 v) { return v.x * 10 + v.y; }

[numthreads(1, 1, 1)]
void main()
{
    float f = source[0];
    int i = (int)source[2];
    uint u = (uint)source[2];
    result[0] = kind(f);
    result[1] = kind(i);
    result[2] = kind(u);
    result[3] = kind(1u);
    result[4] = kind(1.0);
    result[5] = kind(float2(f, f));
    result[6] = kind(float4(f, f, f, f).xyz);
    result[7] = kind((float2)i);
    result[8] = size(int3(1, 2, 3));
    result[9] = size(u);
    result[10] = signs(source[1]);
    result[11] = parts(f);
    result[12] = parts(float4(1, 2, 3, 4).yz);
    result[13] = kind(int2(1, 2));
    result[14] = signs(u);
    result[15] = parts(int2(i, i + 1));
}
