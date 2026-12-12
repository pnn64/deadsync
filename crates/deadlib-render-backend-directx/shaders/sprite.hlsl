// Feature level 10.0 / shader model 4: no newer shader or GPU features needed.
Texture2D atlas : register(t0);
SamplerState nearest_clamp : register(s0);
struct Input {
    float4 rect : RECT;
    float4 uv : TEXCOORD0;
    float4 tint : COLOR0;
};
struct Output {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    nointerpolation float4 tint : COLOR0;
};
Output vertex(Input i, uint corner) {
    float2 p = float2(corner == 1 || corner == 2 ? 0.5 : -0.5,
                      corner >= 2 ? 0.5 : -0.5);
    Output o;
    o.position = float4(float2(i.rect.x, -i.rect.y) + p * i.rect.zw, 0.0, 1.0);
    o.uv = float2(p.x + 0.5, 0.5 - p.y) * (i.uv.zw - i.uv.xy) + i.uv.xy;
    o.tint = i.tint;
    return o;
}
Output vs_indexed(Input i, uint id : SV_VertexID) {
    return vertex(i, id);
}
Output vs_strip(Input i, uint id : SV_VertexID) {
    // Triangle strip covers the same diagonal as indexed triangles 012,230.
    // Sequence 1,2,0,3: strip generates 120 and 023.
    return vertex(i, id == 0 ? 1 : id == 1 ? 2 : id == 2 ? 0 : 3);
}
float4 ps_main(Output i) : SV_Target {
    return atlas.Sample(nearest_clamp, i.uv) * i.tint;
}
