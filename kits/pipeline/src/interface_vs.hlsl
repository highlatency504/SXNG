cbuffer VertexData : register(b0, space1000)
{
    float2 scale;
    float2 offset;
};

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

Pixel main(Vertex input)
{
    Pixel output;
    output.position = float4(input.position * scale + offset, 0.0, 1.0);
    output.uv = input.uv;
    return output;
}
