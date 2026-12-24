cbuffer Scale : register(b0)
{
    uint multiplier;
    uint addend;
};

Buffer<uint> source : register(t0);
RWBuffer<uint> target : register(u0);

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    target[id.x] = source[id.x] * multiplier + addend;
}
