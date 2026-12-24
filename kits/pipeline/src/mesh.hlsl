cbuffer MeshData : register(b0, space1000)
{
    float4 tint;
};

struct Payload
{
    float green;
};

struct Vertex
{
    float4 position : SV_Position;
    float4 color : COLOR0;
};

groupshared Payload shared_payload;

[numthreads(1, 1, 1)]
void amplify(uint group : SV_GroupID)
{
    shared_payload.green = 0.6;
    DispatchMesh(1, 1, 1, shared_payload);
}

void quad(float4 color, out Vertex vertices[4], out uint3 triangles[2])
{
    SetMeshOutputCounts(4, 2);
    vertices[0].position = float4(-1.0, 1.0, 0.0, 1.0);
    vertices[1].position = float4(1.0, 1.0, 0.0, 1.0);
    vertices[2].position = float4(1.0, -1.0, 0.0, 1.0);
    vertices[3].position = float4(-1.0, -1.0, 0.0, 1.0);
    [unroll]
    for (uint index = 0; index < 4; ++index)
    {
        vertices[index].color = color;
    }
    triangles[0] = uint3(0, 1, 2);
    triangles[1] = uint3(0, 2, 3);
}

[outputtopology("triangle")]
[numthreads(1, 1, 1)]
void direct(out vertices Vertex vertices[4], out indices uint3 triangles[2])
{
    quad(float4(tint.rgb, 1.0), vertices, triangles);
}

[outputtopology("triangle")]
[numthreads(1, 1, 1)]
void amplified(in payload Payload input, out vertices Vertex vertices[4], out indices uint3 triangles[2])
{
    quad(float4(tint.r, input.green, tint.b, 1.0), vertices, triangles);
}

float4 shade(Vertex input) : SV_Target
{
    return input.color;
}
