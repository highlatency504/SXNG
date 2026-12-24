cbuffer PixelData : register(b0, space1000)
{
    float4 tint;
};

cbuffer Bias : register(b0, space1001)
{
    float4 bias;
};

Texture2D<float4> image : register(t0, space1001);
SamplerState nearest : register(s0, space1002);

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    return image.Sample(nearest, uv) * tint + bias;
}
