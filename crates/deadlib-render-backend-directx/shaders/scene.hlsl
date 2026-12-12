// Full native sprite, mesh and model contract. Shader model 4.0.
cbuffer Camera : register(b0) { column_major float4x4 projection; };
cbuffer Yuv : register(b0) { float4 levels; float4 coeffs; };
Texture2D primary : register(t0);
Texture2D secondary : register(t1);
Texture2D third : register(t2);
SamplerState sampler0 : register(s0);
SamplerState sampler1 : register(s1);
float4 clip_position(float4 p) {
    // Convert OpenGL depth [-w,+w] to Direct3D [0,+w]. D3D's target
    // rows already run top-down, so AFT and main use the same camera.
    p.z = (p.z + p.w) * 0.5;
    return p;
}
struct SpriteIn {
    float4 center : CENTER;
    float4 size_rot : SIZE_ROT;
    float4 tint : COLOR0;
    float4 uv_transform : TEXCOORD0;
    float4 offset_rot : OFFSET_ROT;
    float4 edge : EDGE;
    float mask : MASK;
};
struct SpriteOut {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float2 quad : TEXCOORD1;
    nointerpolation float4 tint : COLOR0;
    nointerpolation float4 edge : EDGE;
    nointerpolation float mask : MASK;
};
SpriteOut sprite_vertex(SpriteIn i,uint corner) {
    float2 p=float2(corner==1||corner==2?0.5:-0.5,corner>=2?0.5:-0.5);
    float2 local=p*i.size_rot.xy;
    float s=i.size_rot.z,c=i.size_rot.w;
    float2 rotated=float2(c*local.x-s*local.y,s*local.x+c*local.y);
    float so=i.offset_rot.z,co=i.offset_rot.w;
    float2 offset_world=float2(co*i.offset_rot.x-so*i.offset_rot.y,so*i.offset_rot.x+co*i.offset_rot.y);
    float3 world=float3(i.center.xy+rotated+offset_world,i.center.z);
    SpriteOut o;
    o.position=clip_position(mul(projection,float4(world,1)));
    o.quad=float2(p.x+0.5,0.5-p.y);
    o.uv=o.quad*i.uv_transform.xy+i.uv_transform.zw;
    o.tint=i.tint;o.edge=i.edge;o.mask=i.mask;
    return o;
}
SpriteOut vs_sprite(SpriteIn i,uint id:SV_VertexID) {return sprite_vertex(i,id);}
SpriteOut vs_sprite_strip(SpriteIn i,uint id:SV_VertexID) {return sprite_vertex(i,id==0?1:id==1?2:id==2?0:3);}
float4 sprite_color(SpriteOut i,float4 texel) {
    float f=1;
    if(i.edge.x>0)f=min(f,saturate(i.quad.x/i.edge.x));
    if(i.edge.y>0)f=min(f,saturate((1-i.quad.x)/i.edge.y));
    if(i.edge.z>0)f=min(f,saturate(i.quad.y/i.edge.z));
    if(i.edge.w>0)f=min(f,saturate((1-i.quad.y)/i.edge.w));
    float4 color=texel*i.tint;
    if(i.mask>0.5)color=float4(i.tint.rgb,texel.a*i.tint.a);
    color.a*=f;
    return color;
}
float4 ps_sprite(SpriteOut i):SV_Target {return sprite_color(i,primary.Sample(sampler0,i.uv));}
float4 ps_yuv(SpriteOut i):SV_Target {
    float y=primary.Sample(sampler0,i.uv).r*levels.x+levels.y;
    float u=secondary.Sample(sampler0,i.uv).r*levels.z+levels.w;
    float v=third.Sample(sampler0,i.uv).r*levels.z+levels.w;
    return sprite_color(i,float4(y+coeffs.x*v,y+coeffs.y*u+coeffs.z*v,y+coeffs.w*u,1));
}
struct MeshIn {float2 pos:POSITION; float4 color:COLOR0;};
struct MeshOut {float4 position:SV_Position; float4 color:COLOR0;};
MeshOut vs_mesh(MeshIn i) {
    MeshOut o;o.position=clip_position(mul(projection,float4(i.pos,0,1)));o.color=i.color;return o;
}
float4 ps_mesh(MeshOut i):SV_Target{return i.color;}
struct ModelIn {
    float4 normal:NORMAL;
    float3 pos:POSITION;
    float2 uv:TEXCOORD0;
    float4 color:COLOR0;
    float2 texmatrix:TEXMATRIX;
    float4 col0:MODEL0;float4 col1:MODEL1;float4 col2:MODEL2;float4 col3:MODEL3;
    float4 tint:COLOR1;float4 uvparams:TEXCOORD1;float4 flags:FLAGS;
    float4 row0:SPHERE0;float4 row1:SPHERE1;float4 row2:SPHERE2;
    float4 additive_uv:TEXCOORD2;
};
struct ModelOut {
    float4 position:SV_Position;
    float2 uv:TEXCOORD0;
    float4 color:COLOR0;
    float mask:MASK;
    float cull:CULL;
    float2 additive_uv:TEXCOORD1;
    float additive:ADDITIVE;
};
float2 sphere_uv(ModelIn i) {
    float3 a0=float3(i.row0.x,i.row1.x,i.row2.x);
    float3 a1=float3(i.row0.y,i.row1.y,i.row2.y);
    float3 a2=float3(i.row0.z,i.row1.z,i.row2.z);
    float3 cof0=cross(a1,a2),cof1=cross(a2,a0),cof2=cross(a0,a1);
    float3 n=(cof0*i.normal.x+cof1*i.normal.y+cof2*i.normal.z)*sign(dot(a0,cof0));
    float4 p=float4(i.pos,1);
    float3 eye=float3(dot(i.row0,p),dot(i.row1,p),dot(i.row2,p));
    float3 r=reflect(eye/max(length(eye),1e-20),n/max(length(n),1e-20));
    return r.xy/max(2*length(r+float3(0,0,1)),1e-20)+0.5;
}
ModelOut vs_model(ModelIn i) {
    ModelOut o;
    float4 world=i.col0*i.pos.x+i.col1*i.pos.y+i.col2*i.pos.z+i.col3;
    o.position=clip_position(mul(projection,world));
    int mode=(int)i.normal.w;
    float2 uv=i.uv,extra=i.uv;
    if((mode&3)!=0&&i.flags.z<0.5) {
        float2 sphere=sphere_uv(i);
        if((mode&1)!=0)uv=sphere;
        if((mode&2)!=0)extra=sphere;
    }
    o.uv=uv*i.uvparams.xy+i.uvparams.zw+i.flags.xy*(i.texmatrix-1);
    o.additive_uv=extra*i.additive_uv.xy+i.additive_uv.zw;
    o.color=i.color*i.tint;o.mask=i.flags.z;o.cull=i.flags.w;o.additive=(float)((mode&4)!=0);
    return o;
}
float4 ps_model(ModelOut i,bool front:SV_IsFrontFace):SV_Target {
    if((i.cull>0.5&&i.cull<1.5&&!front)||(i.cull>1.5&&front))discard;
    float4 texel=primary.Sample(sampler0,i.uv), color=texel*i.color;
    if(i.mask>0.5)color=float4(i.color.rgb,texel.a*i.color.a);
    else if(i.additive>0.5) {
        float4 refl=secondary.Sample(sampler1,i.additive_uv);
        color=float4(min(color.rgb+refl.rgb,1),color.a*refl.a);
    }
    if(color.a<=1.0/256.0)discard;
    return color;
}
