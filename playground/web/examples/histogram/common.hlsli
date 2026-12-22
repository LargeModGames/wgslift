static const uint Bins = 128;

cbuffer Picture : register(b0)
{
    float exposure = 1;
    float contrast = 1;
};

float3 adjust(float3 color)
{
    return saturate((pow(saturate(color), 1 / exposure) - 0.5) * contrast + 0.5);
}
