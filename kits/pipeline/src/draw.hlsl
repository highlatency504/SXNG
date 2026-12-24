cbuffer Tint : register(b0)
{
    float4 tint;
};

Texture2D<float4> image : register(t0);
SamplerState nearest : register(s0);

struct Vertex
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Pixel vs_main(Vertex input)
{
    Pixel output;
    output.position = float4(input.position, 0.0, 1.0);
    output.uv = input.uv;
    return output;
}

float4 ps_main(Pixel input) : SV_Target
{
    return image.Sample(nearest, input.uv) * tint;
}
